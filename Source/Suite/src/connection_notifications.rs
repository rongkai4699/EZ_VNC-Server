//! LocalSystem publishes connection notices to the existing user-session tray.
use crate::{
    app::{wide, win_error},
    language::Language,
    rfb::ConnectionEvent,
};
use std::{
    ptr::{null_mut, NonNull},
    sync::atomic::{AtomicU64, Ordering},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE,
    },
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, SECURITY_ATTRIBUTES,
    },
    System::{Memory::*, SystemInformation::GetTickCount64},
};

const CAPACITY: u64 = 64;
const MAX_AGE: u64 = 15;
const TIME_MASK: u64 = (1 << 30) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notice {
    pub event: ConnectionEvent,
    pub language: Language,
}

#[repr(C)]
struct Queue {
    head: AtomicU64,
    records: [AtomicU64; CAPACITY as usize],
}

impl Queue {
    fn publish(&self, notice: Notice, seconds: u64) {
        let head = self.head.load(Ordering::Relaxed);
        let sequence = head + 1;
        // One atomic slot keeps the sequence, monotonic timestamp and notice together.
        let record = (sequence << 32)
            | ((seconds & TIME_MASK) << 2)
            | (u64::from(notice.language == Language::English) << 1)
            | u64::from(notice.event == ConnectionEvent::Connected);
        self.records[(head % CAPACITY) as usize].store(record, Ordering::Release);
        self.head.store(sequence, Ordering::Release);
    }

    fn read(&self, cursor: &mut u64, seconds: u64) -> Vec<Notice> {
        let head = self.head.load(Ordering::Acquire);
        let start = (*cursor).min(head).max(head.saturating_sub(CAPACITY));
        let mut notices = Vec::new();
        for sequence in start + 1..=head {
            let record = self.records[((sequence - 1) % CAPACITY) as usize].load(Ordering::Acquire);
            let age = seconds.wrapping_sub((record >> 2) & TIME_MASK) & TIME_MASK;
            if (record >> 32) != (sequence & u64::from(u32::MAX)) || age > MAX_AGE {
                continue;
            }
            notices.push(Notice {
                event: if record & 1 != 0 {
                    ConnectionEvent::Connected
                } else {
                    ConnectionEvent::Disconnected
                },
                language: if record & 2 != 0 {
                    Language::English
                } else {
                    Language::TraditionalChinese
                },
            });
        }
        *cursor = head;
        notices
    }
}

fn name(pid: u32) -> Vec<u16> {
    wide(format!("Global\\EZ_VNC.ServerConnectionNotices.{pid}"))
}

fn seconds() -> u64 {
    (unsafe { GetTickCount64() }) / 1000
}

struct View {
    pointer: NonNull<Queue>,
    handle: HANDLE,
}
impl View {
    fn map(handle: HANDLE, access: FILE_MAP) -> Result<Self, String> {
        let view = unsafe { MapViewOfFile(handle, access, 0, 0, std::mem::size_of::<Queue>()) };
        if let Some(pointer) = NonNull::new(view.Value.cast()) {
            // The handle keeps the mapping name available to other sessions.
            Ok(Self { pointer, handle })
        } else {
            let error = win_error("Map connection notices");
            unsafe { CloseHandle(handle) };
            Err(error)
        }
    }

    fn queue(&self) -> &Queue {
        // Win32 maps aligned, zero-initialized pages. All accesses are atomic.
        unsafe { self.pointer.as_ref() }
    }
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.pointer.as_ptr().cast(),
            });
            CloseHandle(self.handle);
        }
    }
}

pub struct Publisher(View);
impl Publisher {
    pub fn new() -> Result<Self, String> {
        Self::create(&name(std::process::id()))
    }

    fn create(name: &[u16]) -> Result<Self, String> {
        unsafe {
            let mut descriptor = null_mut();
            // LocalSystem and administrators own the mapping. Authenticated local
            // users can map it read-only, with no service config or client data.
            let acl = wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x0004;;;AU)");
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                acl.as_ptr(),
                1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(win_error("Build connection notice ACL"));
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &attributes,
                PAGE_READWRITE,
                0,
                std::mem::size_of::<Queue>() as u32,
                name.as_ptr(),
            );
            let result = if handle.is_null() {
                Err(win_error("Create connection notices"))
            } else if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                Err("Connection notice mapping already exists".into())
            } else {
                View::map(handle, FILE_MAP_WRITE).map(Self)
            };
            LocalFree(descriptor as _);
            result
        }
    }

    pub fn publish(&mut self, notice: Notice) {
        self.0.queue().publish(notice, seconds());
    }
}

#[derive(Default)]
pub struct Cursor {
    pid: u32,
    sequence: u64,
}
impl Cursor {
    pub fn poll(&mut self, pid: u32) -> Vec<Notice> {
        if pid != self.pid {
            self.pid = pid;
            self.sequence = 0;
        }
        if pid == 0 {
            return Vec::new();
        }
        self.read(&name(pid))
    }

    fn read(&mut self, name: &[u16]) -> Vec<Notice> {
        let handle = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
        if handle.is_null() {
            return Vec::new();
        }
        View::map(handle, FILE_MAP_READ).map_or_else(
            |_| Vec::new(),
            |view| view.queue().read(&mut self.sequence, seconds()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONNECTED: Notice = Notice {
        event: ConnectionEvent::Connected,
        language: Language::TraditionalChinese,
    };
    const DISCONNECTED: Notice = Notice {
        event: ConnectionEvent::Disconnected,
        language: Language::English,
    };

    #[test]
    fn windows_mapping_delivers_ordered_notices_to_independent_readers() {
        let name = wide(format!("Local\\EZ_VNC.NoticeTest.{}", std::process::id()));
        let mut publisher = Publisher::create(&name).unwrap();
        let mut first = Cursor::default();
        let mut second = Cursor::default();
        assert!(first.read(&name).is_empty());
        publisher.publish(CONNECTED);
        publisher.publish(DISCONNECTED);
        assert_eq!(first.read(&name), [CONNECTED, DISCONNECTED]);
        assert!(first.read(&name).is_empty());
        assert_eq!(second.read(&name), [CONNECTED, DISCONNECTED]);
        drop(publisher);
        assert!(first.read(&name).is_empty());
    }

    #[test]
    fn ignores_expired_and_overwritten_records() {
        let queue = Queue {
            head: AtomicU64::new(0),
            records: std::array::from_fn(|_| AtomicU64::new(0)),
        };
        let mut cursor = 0;
        for _ in 0..CAPACITY + 1 {
            queue.publish(CONNECTED, 1);
        }
        assert_eq!(queue.read(&mut cursor, 2).len(), CAPACITY as usize);
        queue.publish(CONNECTED, 2);
        queue.publish(DISCONNECTED, MAX_AGE + 3);
        assert_eq!(queue.read(&mut cursor, MAX_AGE + 3), [DISCONNECTED]);
    }
}
