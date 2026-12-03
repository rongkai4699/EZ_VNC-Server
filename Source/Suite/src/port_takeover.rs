//! Explicit Server start can release matching local TCP listeners.
use crate::{app::*, manager};
use std::{
    collections::BTreeMap,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, ToSocketAddrs},
    path::{Path, PathBuf},
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6, WSAEACCES, WSAEADDRINUSE},
    System::{SystemInformation::GetSystemWindowsDirectoryW, Threading::*},
    UI::WindowsAndMessaging::*,
};

fn rows<T: Copy>(family: u32) -> Result<Vec<T>, String> {
    let mut required = 0;
    for _ in 0..4 {
        // MIB_TCP{,6}TABLE_OWNER_PID starts with a DWORD count and DWORD-aligned rows.
        let mut buffer = vec![0u32; (required as usize).div_ceil(4)];
        let data = if buffer.is_empty() {
            null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        let code = unsafe {
            GetExtendedTcpTable(
                data,
                &mut required,
                0,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if code != NO_ERROR {
            return Err(io::Error::from_raw_os_error(code as i32).to_string());
        }
        let count = buffer.first().copied().unwrap_or(0) as usize;
        if count > buffer.len().saturating_sub(1) * 4 / std::mem::size_of::<T>() {
            return Err("TCP 監聽清單格式無效。".into());
        }
        if count == 0 {
            return Ok(Vec::new());
        }
        return Ok(unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().add(1).cast::<T>(), count)
        }
        .to_vec());
    }
    Err("TCP 監聽清單持續變動，請重新啟動 VNC。".into())
}
fn overlaps(request: SocketAddr, ip: IpAddr, port: u16, scope: u32) -> bool {
    if request.port() != port || request.is_ipv4() != ip.is_ipv4() {
        return false;
    }
    if request.ip().is_unspecified() || ip.is_unspecified() {
        return true;
    }
    request.ip() == ip
        && match request {
            SocketAddr::V4(_) => true,
            SocketAddr::V6(address) => {
                address.scope_id() == 0 || scope == 0 || address.scope_id() == scope
            }
        }
}
fn owners(address: SocketAddr) -> Result<Vec<u32>, String> {
    let mut result: Vec<_> = if address.is_ipv4() {
        rows::<MIB_TCPROW_OWNER_PID>(AF_INET as u32)?
            .into_iter()
            .filter_map(|row| {
                let ip = Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).into();
                overlaps(address, ip, u16::from_be(row.dwLocalPort as u16), 0)
                    .then_some(row.dwOwningPid)
            })
            .collect()
    } else {
        rows::<MIB_TCP6ROW_OWNER_PID>(AF_INET6 as u32)?
            .into_iter()
            .filter_map(|row| {
                let ip = Ipv6Addr::from(row.ucLocalAddr).into();
                overlaps(
                    address,
                    ip,
                    u16::from_be(row.dwLocalPort as u16),
                    row.dwLocalScopeId,
                )
                .then_some(row.dwOwningPid)
            })
            .collect()
    };
    result.sort_unstable();
    result.dedup();
    Ok(result)
}

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
fn process_image(process: &Process) -> Result<PathBuf, String> {
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    if unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &mut len) } == 0 {
        return Err(win_error("讀取占用埠的程式路徑"));
    }
    use std::os::windows::ffi::OsStringExt;
    Ok(std::ffi::OsString::from_wide(&path[..len as usize]).into())
}
fn windows_directory() -> Result<PathBuf, String> {
    let mut path = vec![0u16; 32768];
    let len = unsafe { GetSystemWindowsDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if len == 0 || len >= path.len() {
        return Err(win_error("取得 Windows 系統目錄"));
    }
    use std::os::windows::ffi::OsStringExt;
    Ok(std::ffi::OsString::from_wide(&path[..len]).into())
}
fn path_equal(left: &Path, right: &Path) -> bool {
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

struct Conflict {
    pid: u32,
    process: Process,
    image: PathBuf,
    targets: Vec<SocketAddr>,
    service: Option<manager::PortService>,
}
impl Conflict {
    fn inspect(
        spec: &AppSpec,
        pid: u32,
        targets: Vec<SocketAddr>,
        protected: &[u32],
        windows: &Path,
    ) -> Result<Option<Self>, String> {
        if pid <= 4 || pid == std::process::id() || protected.contains(&pid) {
            return Err(format!("TCP {} 由受保護的 PID {pid} 使用。", targets[0]));
        }
        let handle = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                pid,
            )
        };
        if handle.is_null() {
            let error = win_error("無法開啟占用埠的程序");
            if still_owns(pid, &targets)? {
                return Err(format!("TCP {} PID {pid}：{error}", targets[0]));
            }
            return Ok(None);
        }
        let mut process = Process(handle);
        if unsafe { WaitForSingleObject(handle, 0) } != WAIT_TIMEOUT || !still_owns(pid, &targets)?
        {
            return Ok(None);
        }
        let mut critical = 0;
        if unsafe { IsProcessCritical(handle, &mut critical) } == 0 {
            return Err(win_error("無法確認占用埠的程序是否受保護"));
        }
        let image = process_image(&process)?;
        if critical != 0
            || image.ancestors().any(|part| path_equal(part, windows))
            || path_equal(&image, &spec.exe)
        {
            return Err(format!(
                "TCP {} 由受保護的程序 {}（PID {pid}）使用。",
                targets[0],
                image.display()
            ));
        }
        let service =
            manager::port_service(pid).map_err(|error| format!("TCP {}：{error}", targets[0]))?;
        if service.is_none() {
            let terminate = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
            if terminate.is_null() {
                let error = win_error("無法取得占用程式的結束權限");
                if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_TIMEOUT
                    && still_owns(pid, &targets)?
                {
                    return Err(format!("TCP {} PID {pid}：{error}", targets[0]));
                }
                return Ok(None);
            }
            let terminate = Process(terminate);
            // The original process must still be alive after opening the second handle.
            if unsafe { WaitForSingleObject(process.0, 0) } != WAIT_TIMEOUT {
                return Ok(None);
            }
            process = terminate;
        }
        Ok(Some(Self {
            pid,
            process,
            image,
            targets,
            service,
        }))
    }

    fn release(self, spec: &AppSpec) -> Result<(), String> {
        let description = format!(
            "{}（PID {}，TCP {:?}）",
            self.image.display(),
            self.pid,
            self.targets
        );
        if !self.blocks()? {
            return Ok(());
        }
        if let Some(service) = self.service {
            let name = service.name.clone();
            service
                .stop()
                .map_err(|error| format!("無法釋放 {description}：{error}"))?;
            spec.log(&format!(
                "釋放 VNC 通訊埠：已停止服務 {name}，{description}"
            ));
            return Ok(());
        }
        let mut close = CloseWindows {
            pid: self.pid,
            sent: false,
        };
        unsafe {
            EnumWindows(Some(close_window), &mut close as *mut _ as isize);
        }
        if close.sent && unsafe { WaitForSingleObject(self.process.0, 1500) } == WAIT_OBJECT_0 {
            spec.log(&format!("釋放 VNC 通訊埠：程式已關閉，{description}"));
            return Ok(());
        }
        // Recheck the listener and the pinned process immediately before termination.
        if !self.blocks()? {
            return Ok(());
        }
        if unsafe { TerminateProcess(self.process.0, 1) } == 0 {
            let error = win_error("結束占用埠的程序失敗");
            if self.blocks()? {
                return Err(format!("{description}：{error}"));
            }
            return Ok(());
        }
        if unsafe { WaitForSingleObject(self.process.0, 3000) } != WAIT_OBJECT_0 {
            return Err(format!("等待占用埠的程序結束逾時，{description}。"));
        }
        spec.log(&format!("釋放 VNC 通訊埠：已結束程序，{description}"));
        Ok(())
    }
    fn blocks(&self) -> Result<bool, String> {
        Ok(
            unsafe { WaitForSingleObject(self.process.0, 0) } == WAIT_TIMEOUT
                && still_owns(self.pid, &self.targets)?,
        )
    }
}
fn still_owns(pid: u32, targets: &[SocketAddr]) -> Result<bool, String> {
    for target in targets {
        if owners(*target)?.contains(&pid) {
            return Ok(true);
        }
    }
    Ok(false)
}
struct CloseWindows {
    pid: u32,
    sent: bool,
}
unsafe extern "system" fn close_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let context = &mut *(lparam as *mut CloseWindows);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == context.pid && IsWindowVisible(hwnd) != 0 {
        context.sent |= PostMessageW(hwnd, WM_CLOSE, 0, 0) != 0;
    }
    1
}

pub fn ensure_available(
    spec: &AppSpec,
    endpoints: &[(&str, u16)],
    takeover: bool,
    protected: &[u32],
) -> Result<(), String> {
    let mut blocked = Vec::new();
    let mut by_pid = BTreeMap::<u32, Vec<SocketAddr>>::new();
    for &(host, port) in endpoints {
        let mut addresses = (host, port).to_socket_addrs().map_err(|e| e.to_string())?;
        let address = addresses
            .next()
            .ok_or_else(|| format!("無法解析監聽位址 {host}。"))?;
        if addresses.any(|other| other != address) {
            // Keep DNS bind selection without choosing a process on an ambiguous address.
            let listener = TcpListener::bind((host, port)).map_err(|error| {
                format!("TCP {host}:{port} 有多個監聽位址，無法安全辨識占用者：{error}")
            })?;
            let bound = listener.local_addr().map_err(|error| error.to_string())?;
            if owners(bound)?
                .into_iter()
                .any(|pid| pid != std::process::id())
            {
                return Err(format!(
                    "TCP {host}:{port} 有多個監聽位址。請指定網卡的 IP 位址後再啟動。"
                ));
            }
            continue;
        }
        let error = TcpListener::bind(address).err();
        if let Some(error) = &error {
            if !matches!(error.raw_os_error(), Some(WSAEADDRINUSE | WSAEACCES)) {
                return Err(format!("無法監聽 TCP {address}：{error}"));
            }
        }
        // Some Windows binds succeed alongside dual-stack listeners. Check the
        // actual listener table even when the probe succeeded.
        let owners = owners(address)?;
        if owners.is_empty() {
            if let Some(error) = error {
                return Err(format!("無法確認 TCP {address} 的監聽占用者：{error}"));
            }
            continue;
        }
        if !takeover {
            return Err(format!("TCP {address} 已由程序使用（PID {owners:?}）。"));
        }
        blocked.push(address);
        for pid in owners {
            by_pid.entry(pid).or_default().push(address);
        }
    }
    if blocked.is_empty() {
        return Ok(());
    }
    let windows = windows_directory()?;
    let mut conflicts = Vec::new();
    for (pid, addresses) in by_pid {
        if let Some(conflict) = Conflict::inspect(spec, pid, addresses, protected, &windows)? {
            conflicts.push(conflict);
        }
    }
    for conflict in conflicts {
        conflict.release(spec)?;
    }

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut reservations = Vec::new();
    for address in blocked {
        loop {
            let remaining = owners(address)?;
            if !remaining.is_empty() {
                if Instant::now() >= deadline {
                    return Err(format!("TCP {address} 仍被占用（PID {remaining:?}）。"));
                }
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            match TcpListener::bind(address) {
                Ok(listener) => {
                    reservations.push(listener);
                    break;
                }
                Err(error)
                    if Instant::now() < deadline
                        && matches!(error.raw_os_error(), Some(WSAEADDRINUSE | WSAEACCES)) =>
                {
                    thread::sleep(Duration::from_millis(100))
                }
                Err(error) => return Err(format!("TCP {address} 仍無法監聽：{error}")),
            }
        }
    }
    Ok(())
}
