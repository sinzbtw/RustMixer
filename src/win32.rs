//! Native GDI comparison. State lives on one GUI thread until both windows close.
use rustmixer_lab::lab::Lab;
use std::{
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    w,
};

#[derive(Clone, Copy)]
enum Drag {
    Split,
    Threshold(usize),
}

struct Ui {
    lab: Lab,
    details: HWND,
    split: f32,
    offset: [usize; 2],
    reverse: bool,
    light: bool,
    drag: Option<Drag>,
    summary: String,
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

// The memory DC and all selected objects are owned for a single WM_PAINT.
struct Canvas(HDC);
impl Canvas {
    fn fill(&self, r: RECT, color: u32) {
        unsafe {
            let brush = CreateSolidBrush(color);
            FillRect(self.0, &r, brush);
            DeleteObject(brush);
        }
    }
    fn text(&self, mut r: RECT, s: &str, color: u32) {
        let mut wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            SetTextColor(self.0, color);
            DrawTextW(
                self.0,
                wide.as_mut_ptr(),
                wide.len() as i32,
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
            );
        }
    }
}

const HEADER: i32 = 116;
const ROW: i32 = 80;
impl Ui {
    fn mid(&self, width: i32) -> i32 {
        (width as f32 * self.split) as i32
    }
    fn bounds(&self, width: i32, right: bool) -> (i32, i32) {
        if right {
            (self.mid(width) + 25, width - 36)
        } else {
            (36, self.mid(width) - 25)
        }
    }
    fn draw(&self, c: Canvas, w: i32, h: i32, details: bool) {
        let (bg, panel, ink, track) = if self.light {
            (0xf4efe9, 0xffffff, 0x342116, 0xe9e0d7)
        } else {
            (0x1b1410, 0x2c221c, 0xfff6f1, 0x4c3e35)
        };
        c.fill(rect(0, 0, w, h), bg);
        if details {
            c.text(rect(18, 0, w - 12, h), &self.summary, ink);
            return;
        }
        c.text(rect(20, 16, 200, 54), "RustMixer", ink);
        for (i, title) in ["Tray", "Inspect", "Theme", "Swap"].iter().enumerate() {
            let x = w - 107 - i as i32 * 96;
            c.fill(rect(x, 18, x + 87, 54), panel);
            c.text(rect(x + 14, 18, x + 86, 54), title, ink);
        }
        c.text(rect(20, h - 42, w - 16, h - 8), &self.summary, ink);
        for right in [false, true] {
            let input = right == self.reverse;
            let (l, r) = self.bounds(w, right);
            let group = usize::from(!input);
            c.fill(rect(l - 16, 68, r + 16, h - 48), panel);
            c.text(
                rect(l, 78, r, 108),
                if input { "Capture" } else { "Playback" },
                ink,
            );
            let rows = self
                .lab
                .monitor
                .rows
                .iter()
                .filter(|row| row.input == input)
                .skip(self.offset[group]);
            for (i, row) in rows.enumerate() {
                let y = HEADER + i as i32 * ROW;
                if y + ROW > h - 48 {
                    break;
                }
                c.text(rect(l, y, r, y + 26), &row.name, ink);
                c.fill(rect(l, y + 30, r, y + 36), track);
                let level = row.db.unwrap_or(-60);
                c.fill(
                    rect(l, y + 30, l + (r - l) * (60 + level) / 60, y + 36),
                    if row.exceeds() { 0x549bf1 } else { 0x9ebe19 },
                );
                let x = l + (r - 74 - l) * (60 + row.threshold) / 60;
                c.fill(rect(l, y + 54, r - 74, y + 58), track);
                c.fill(rect(x - 4, y + 48, x + 4, y + 64), ink);
                let db = if row.db.is_some() {
                    format!("{} dB", row.threshold)
                } else {
                    "N/A".into()
                };
                c.text(rect(r - 61, y + 42, r, y + 69), &db, ink);
            }
        }
    }
    fn scroll(&mut self, right: bool, height: i32, up: bool) {
        let input = right == self.reverse;
        let count = self
            .lab
            .monitor
            .rows
            .iter()
            .filter(|r| r.input == input)
            .count();
        let shown = ((height - 48 - HEADER) / ROW).max(1) as usize;
        let pos = &mut self.offset[usize::from(!input)];
        *pos = pos
            .saturating_add_signed(if up { -1 } else { 1 })
            .min(count.saturating_sub(shown));
    }
    fn press(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let right = x > self.mid(w);
        let input = right == self.reverse;
        if (18..54).contains(&y) && (21..=395).contains(&(w - x)) {
            match (w - x - 21) / 96 {
                0 => {
                    self.lab.hide();
                }
                1 => unsafe {
                    ShowWindow(self.details, SW_SHOW);
                },
                2 => self.light = !self.light,
                3 => self.reverse = !self.reverse,
                _ => {}
            }
        } else if y >= 68 && y < h - 48 && (x - self.mid(w)).abs() <= 8 {
            self.drag = Some(Drag::Split);
        } else if y >= HEADER && (y - HEADER) % ROW >= 40 && y < h - 48 {
            let row = self.offset[usize::from(!input)] + ((y - HEADER) / ROW) as usize;
            let (l, r) = self.bounds(w, right);
            if (l - 5..=r - 69).contains(&x) {
                self.drag = self
                    .lab
                    .monitor
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.input == input)
                    .nth(row)
                    .map(|(idx, _)| Drag::Threshold(idx));
            }
        }
    }

    fn moved(&mut self, x: i32, width: i32) {
        match self.drag {
            Some(Drag::Split) => self.split = (x as f32 / width as f32).clamp(0.32, 0.68),
            Some(Drag::Threshold(i)) => {
                let (l, r) = self.bounds(width, self.lab.monitor.rows[i].input == self.reverse);
                self.lab.monitor.rows[i].threshold =
                    ((x - l) * 60 / (r - l - 74).max(1)).clamp(0, 60) - 60;
            }
            None => {}
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Only the main window and the inspector receive this non-owning pointer.
    // It is installed after creation and lives until DestroyWindow returns.
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Ui;
        if state.is_null() {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let details = hwnd == (*state).details;
        let mut size = RECT::default();
        GetClientRect(hwnd, &mut size);
        let (width, height) = (size.right, size.bottom);
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        match msg {
            WM_TIMER => {
                if (*state).lab.restore() {
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                }
                if !(*state).lab.tick() {
                    PostQuitMessage(0);
                } else if !(*state).lab.hidden {
                    let summary = (*state).lab.monitor.summary();
                    if (*state).summary != summary {
                        (*state).summary = summary;
                        InvalidateRect(hwnd, null(), 0);
                        InvalidateRect((*state).details, null(), 0);
                    }
                    if (*state).lab.changed {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: if details { 440 } else { 640 },
                    y: if details { 120 } else { 360 },
                };
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let screen = BeginPaint(hwnd, &mut ps);
                let dc = CreateCompatibleDC(screen);
                let bitmap = CreateCompatibleBitmap(screen, width, height);
                let old = SelectObject(dc, bitmap);
                let font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                SetBkMode(dc, TRANSPARENT as i32);
                (*state).draw(Canvas(dc), width, height, details);
                BitBlt(screen, 0, 0, width, height, dc, 0, 0, SRCCOPY);
                SelectObject(dc, font);
                SelectObject(dc, old);
                DeleteObject(bitmap);
                DeleteDC(dc);
                EndPaint(hwnd, &ps);
            }
            WM_LBUTTONDOWN if !details => {
                (*state).press(x, y, width, height);
                if (*state).lab.hidden {
                    ShowWindow((*state).details, SW_HIDE);
                    ShowWindow(hwnd, SW_HIDE);
                }
                if (*state).drag.is_some() {
                    SetCapture(hwnd);
                    (*state).moved(x, width);
                }
                InvalidateRect(hwnd, null(), 0);
                InvalidateRect((*state).details, null(), 0);
            }
            WM_MOUSEMOVE if (*state).drag.is_some() && !details => {
                (*state).moved(x, width);
                InvalidateRect(hwnd, null(), 0);
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                (*state).drag = None;
                if msg == WM_LBUTTONUP {
                    ReleaseCapture();
                }
            }
            WM_MOUSEWHEEL if !details => {
                let mut point = POINT { x, y };
                ScreenToClient(hwnd, &mut point);
                (*state).scroll(point.x > (*state).mid(width), height, (wp >> 16) as i16 > 0);
                InvalidateRect(hwnd, null(), 0);
            }
            WM_CLOSE => {
                if details {
                    ShowWindow(hwnd, SW_HIDE);
                } else {
                    PostQuitMessage(0);
                }
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut lab = Lab::open(Instant::now())?;
    lab.monitor.sample();
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            hInstance: instance,
            lpfnWndProc: Some(procedure),
            lpszClassName: w!("RustMixer.Native"),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let create = |title, width, height| {
            CreateWindowExW(
                0,
                class.lpszClassName,
                title,
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width,
                height,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        let main = create(w!("RustMixer   /   Win32"), 956, 739);
        let details = create(w!("RustMixer   /   Inspector"), 531, 149);
        if main.is_null() || details.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut ui = Box::new(Ui {
            details,
            summary: lab.monitor.summary(),
            lab,
            split: 0.5,
            offset: [0, 0],
            reverse: false,
            light: false,
            drag: None,
        });
        for handle in [main, details] {
            SetWindowLongPtrW(handle, GWLP_USERDATA, (&mut *ui as *mut Ui) as isize);
        }
        ShowWindow(main, SW_SHOW);
        UpdateWindow(main);
        ui.lab.ready();
        if std::env::args().any(|arg| arg == "--inspector") {
            ShowWindow(details, SW_SHOW);
        }
        if std::env::args().any(|arg| arg == "--tray") && ui.lab.hide() {
            ShowWindow(main, SW_HIDE);
            ShowWindow(details, SW_HIDE);
        }
        if SetTimer(main, 1, 30, None) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut message = MSG::default();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        DestroyWindow(details);
        DestroyWindow(main);
    }
    Ok(())
}
