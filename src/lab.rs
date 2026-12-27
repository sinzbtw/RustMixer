//! Common UI benchmark workload. Neither mixer controls nor PCM access.
use crate::audio::Monitor;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, ProcessStatus::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use windows_sys::w;

const RESTORE: u32 = WM_APP + 3;
static CLICK: AtomicBool = AtomicBool::new(false);
thread_local! {
    static WAKE: std::cell::RefCell<Option<Box<dyn Fn()>>> = const {std::cell::RefCell::new(None)};
}

unsafe extern "system" fn callback(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if msg == RESTORE && l as u32 == WM_LBUTTONUP {
        CLICK.store(true, Ordering::Relaxed);
        WAKE.with_borrow(|cb| {
            if let Some(wake) = cb {
                wake();
            }
        });
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

struct Tray(NOTIFYICONDATAW);
impl Tray {
    fn new() -> Self {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                hInstance: instance,
                lpfnWndProc: Some(callback),
                lpszClassName: w!("RustMixer.Tray"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                0,
                class.lpszClassName,
                w!("RustMixer"),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                instance,
                std::ptr::null(),
            );
            let mut icon = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: RESTORE,
                hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
                ..Default::default()
            };
            for (p, c) in icon
                .szTip
                .iter_mut()
                .zip("RustMixer • Restore".encode_utf16())
            {
                *p = c
            }
            Self(icon)
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        WAKE.with_borrow_mut(|f| *f = None);
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.0);
            DestroyWindow(self.0.hWnd);
        }
    }
}

pub struct Lab {
    pub monitor: Monitor,
    tray: Tray,
    pub hidden: bool,
    pub changed: bool,
    start: Instant,
    limit: Option<Duration>,
    last: Instant,
    intervals: Vec<u32>,
    active: usize,
}

impl Lab {
    /// Deliver the shell notification without polling meters while in the tray.
    pub fn on_restore(&self, f: impl Fn() + 'static) {
        WAKE.with_borrow_mut(|callback| *callback = Some(Box::new(f)));
    }

    pub fn open(start: Instant) -> windows::core::Result<Self> {
        let limit = std::env::args()
            .find_map(|s| s.strip_prefix("--seconds=")?.parse::<u64>().ok())
            .map(Duration::from_secs);
        let monitor = Monitor::open()?;
        Ok(Self {
            monitor,
            tray: Tray::new(),
            hidden: false,
            changed: false,
            start,
            limit,
            last: Instant::now(),
            intervals: Vec::new(),
            active: 0,
        })
    }

    pub fn hide(&mut self) -> bool {
        if self.tray.0.hWnd.is_null() {
            return false;
        }
        self.hidden = unsafe { Shell_NotifyIconW(NIM_ADD, &self.tray.0) != 0 };
        if self.limit.is_some() {
            println!("tray={}", self.hidden);
        }
        self.hidden
    }

    pub fn restore(&mut self) -> bool {
        if self.hidden && CLICK.swap(false, Ordering::Relaxed) {
            unsafe {
                Shell_NotifyIconW(NIM_DELETE, &self.tray.0);
            }
            self.hidden = false;
            self.last = Instant::now();
            return true;
        }
        false
    }

    pub fn tick(&mut self) -> bool {
        if self.limit.is_some_and(|d| self.start.elapsed() >= d) {
            return false;
        }
        if !self.hidden {
            self.changed = self.monitor.sample();
            if self.limit.is_some() {
                let now = Instant::now();
                self.intervals.push((now - self.last).as_micros() as u32);
                self.last = now;
                self.active += self
                    .monitor
                    .rows
                    .iter()
                    .filter(|r| r.db.is_some_and(|db| db > -60))
                    .count();
            }
        }
        true
    }

    pub fn ready(&self) {
        if self.limit.is_some() {
            println!(
                "ready_ms={} {}",
                self.start.elapsed().as_millis(),
                self.monitor.summary()
            );
        }
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        if self.limit.is_none() {
            return;
        }
        self.intervals.sort_unstable();
        let n = self.intervals.len();
        let p95 = self
            .intervals
            .get(n * 95 / 100)
            .copied()
            .unwrap_or_default();
        unsafe {
            let mut mem = PROCESS_MEMORY_COUNTERS_EX::default();
            let size = size_of_val(&mem) as u32;
            if K32GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut mem as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                size,
            ) != 0
            {
                println!(
                    "ticks={n} p95_us={p95} active_readings={} peak_ws={} private_bytes={}",
                    self.active, mem.PeakWorkingSetSize, mem.PrivateUsage
                );
            }
        }
    }
}
