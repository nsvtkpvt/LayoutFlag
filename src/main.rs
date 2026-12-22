#![windows_subsystem = "windows"]
mod audio;
mod config;
mod flag;
mod input;
mod panel;
use config::*;
use std::{
    io,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicPtr, Ordering},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{Accessibility::*, Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const FOREGROUND: u32 = WM_APP + 1;
const CONTROL: u32 = WM_APP + 2;
const PREVIEW: u32 = WM_APP + 3;
const RESTART: u32 = WM_APP + 4;
const CONTEXT: u32 = WM_APP + 5;
const TEXT_CHANGED: u32 = WM_APP + 6;
const EXIT: u32 = WM_APP + 7;
const OPEN: u32 = WM_APP + 8;
const ROW: u32 = WM_APP + 9;
const TOGGLE_MODE: u32 = WM_APP + 11;
static OWNER: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(null_mut());
static TASKBAR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
unsafe fn post(msg: u32, w: usize, l: isize) {
    let h = OWNER.load(Ordering::Acquire);
    if !h.is_null() {
        PostMessageW(h, msg, w, l);
    }
}
unsafe extern "system" fn event(
    _: HWINEVENTHOOK,
    kind: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    post(
        if kind == EVENT_SYSTEM_FOREGROUND {
            FOREGROUND
        } else {
            TEXT_CHANGED
        },
        0,
        0,
    );
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        flag::TRAY => {
            match l as u32 {
                WM_LBUTTONDBLCLK => post(OPEN, 0, 0),
                WM_RBUTTONUP => post(CONTEXT, 0, 0),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            post(EXIT, 0, 0);
            0
        }
        WM_ENDSESSION if w != 0 => {
            post(EXIT, 0, 0);
            0
        }
        _ if msg == TASKBAR.load(Ordering::Relaxed) && msg != 0 => {
            post(RESTART, 0, 0);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
unsafe fn message(h: HWND, s: &str) {
    MessageBoxW(
        h,
        wide(s).as_ptr(),
        wide("LayoutFlag").as_ptr(),
        MB_OK | MB_ICONINFORMATION,
    );
}
struct App {
    dir: PathBuf,
    s: Settings,
    h: HWND,
    panel: HWND,
    flags: flag::Flags,
    input: input::Input,
    player: audio::Player,
    foreground: HWINEVENTHOOK,
    values: HWINEVENTHOOK,
    win: HWND,
    pid: u32,
    tid: u32,
    paused: bool,
    layout: usize,
    lang: String,
    preview: Option<Instant>,
    interval: u32,
    ibeam: HCURSOR,
    tones: Vec<String>,
    selected: Option<usize>,
    dirty: bool,
}
impl App {
    unsafe fn tray(&mut self, reset: bool) {
        self.flags.update(
            &self.dir,
            &self.lang,
            if self.paused {
                " • сон"
            } else if !self.s.enabled {
                " • выключено"
            } else {
                ""
            },
            reset,
        );
    }
    unsafe fn timer(&mut self, ms: u32) {
        if self.interval != ms {
            KillTimer(self.h, 1);
            if ms > 0 {
                SetTimer(self.h, 1, ms, None);
            }
            self.interval = ms;
        }
    }
    unsafe fn save(&mut self) {
        self.dirty = true;
        SetTimer(self.h, 2, 350, None);
    }
    unsafe fn flush(&mut self) {
        KillTimer(self.h, 2);
        if self.dirty {
            match self.s.save(&self.dir) {
                Ok(()) => self.dirty = false,
                Err(e) => message(self.panel, &format!("Настройки не сохранены: {e}")),
            }
        }
    }
    unsafe fn select(&mut self, win: HWND) {
        self.win = win;
        self.pid = 0;
        self.tid = GetWindowThreadProcessId(win, &mut self.pid);
        let path = if self.s.game || self.s.replace {
            input::path(self.pid).unwrap_or_default()
        } else {
            String::new()
        };
        self.input.select(&self.s, &path);
        if !self.values.is_null() {
            UnhookWinEvent(self.values);
            self.values = null_mut();
        }
        let pause = self.s.game && IsIconic(win) == 0 && input::listed(&self.s.games, &path);
        if pause != self.paused {
            self.paused = pause;
            self.layout = 0;
            self.player.stop();
            self.preview = None;
            self.tray(false);
        }
        if pause {
            self.timer(0);
            self.flags.display(None, &self.s);
            self.flush();
            return;
        }
        if self.s.enabled && self.input.allowed && self.pid != 0 {
            self.values = SetWinEventHook(
                EVENT_OBJECT_VALUECHANGE,
                EVENT_OBJECT_VALUECHANGE,
                null_mut(),
                Some(event),
                self.pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
        }
        self.timer(if self.s.enabled { 32 } else { 200 });
    }
    unsafe fn tick(&mut self) {
        let win = GetForegroundWindow();
        if win != self.win {
            self.select(win);
        }
        if self.paused {
            return;
        }
        if self.tid == 0 {
            self.flags.display(None, &self.s);
            return;
        }
        let id = GetKeyboardLayout(self.tid) as usize;
        if id != 0 && id != self.layout {
            if self.layout != 0 && self.s.enabled && self.s.sound {
                let _ = self.player.play(&self.dir, &self.s, false);
            }
            self.layout = id;
            self.lang = flag::language(id as u16);
            self.tray(false);
        }
        if !self.s.enabled {
            self.flags.display(None, &self.s);
            return;
        }
        let mut c = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        let visible = GetCursorInfo(&mut c) != 0 && c.flags == CURSOR_SHOWING;
        let at = self
            .input
            .tick(win, self.tid, self.pid, &self.s, c.ptScreenPos);
        let preview = self
            .preview
            .is_some_and(|t| t.elapsed() < Duration::from_millis(900));
        let p = if visible && (preview || (self.s.mode == 0 && c.hCursor == self.ibeam)) {
            Some(c.ptScreenPos)
        } else {
            at
        };
        self.flags.display(p, &self.s);
        self.timer(if p.is_some() || self.input.allowed || self.s.mode != 0 {
            32
        } else {
            65
        });
    }
    unsafe fn menu(&self) {
        let m = CreatePopupMenu();
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        for (id, text) in [
            (OPEN, "Настройки"),
            (
                TOGGLE_MODE,
                if self.s.enabled {
                    "Выключить режим"
                } else {
                    "Включить режим"
                },
            ),
            (EXIT, "Закрыть"),
        ] {
            AppendMenuW(m, MF_STRING, id as usize, wide(text).as_ptr());
        }
        SetForegroundWindow(self.h);
        let id = TrackPopupMenu(
            m,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            0,
            self.h,
            null(),
        );
        DestroyMenu(m);
        if id != 0 {
            post(id as u32, 0, 0);
        }
        post(WM_NULL, 0, 0);
    }
    // State is owned by this outer loop. Dialog callbacks only enqueue work,
    // including while a native file picker runs its own nested message loop.
    unsafe fn run(&mut self) -> io::Result<()> {
        self.foreground = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if self.foreground.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.select(GetForegroundWindow());
        self.tick();
        if self.layout == 0 {
            self.tray(false);
        }
        if std::env::args_os().any(|a| a == "--settings") {
            post(OPEN, 0, 0);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd == self.h {
                match msg.message {
                    WM_TIMER if msg.wParam == 1 => self.tick(),
                    WM_TIMER if msg.wParam == 2 => self.flush(),
                    FOREGROUND => {
                        self.select(GetForegroundWindow());
                        self.tick();
                    }
                    TEXT_CHANGED => self.input.dirty(),
                    RESTART => self.tray(true),
                    CONTEXT => self.menu(),
                    EXIT => break,
                    OPEN => self.open()?,
                    TOGGLE_MODE => {
                        self.s.enabled = !self.s.enabled;
                        self.player.stop();
                        self.select(GetForegroundWindow());
                        self.tray(false);
                        self.tick();
                        self.save();
                    }
                    PREVIEW => self.slider(msg.wParam as i32),
                    ROW => self.load_row(),
                    CONTROL => {
                        if let Err(e) = self.command(msg.wParam as i32, msg.lParam as i32) {
                            message(self.panel, &e.to_string());
                        }
                    }
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            } else if self.panel.is_null() || IsDialogMessageW(self.panel, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        self.flush();
        Ok(())
    }
}
impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            self.input.reset();
            for hook in [self.foreground, self.values] {
                if !hook.is_null() {
                    UnhookWinEvent(hook);
                }
            }
            if !self.panel.is_null() {
                DestroyWindow(self.panel);
            }
            OWNER.store(null_mut(), Ordering::Release);
        }
    }
}
unsafe fn launch() -> io::Result<()> {
    let class = wide("LayoutFlag.Rust.Window");
    let mutex = CreateMutexW(null(), 0, wide("Local\\LayoutFlag.Portable").as_ptr());
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    if GetLastError() == ERROR_ALREADY_EXISTS {
        let h = FindWindowW(class.as_ptr(), null());
        if !h.is_null() {
            PostMessageW(h, OPEN, 0, 0);
        } else {
            message(
                null_mut(),
                "Другая версия LayoutFlag уже работает. Закройте её через трей.",
            );
        }
        CloseHandle(mutex);
        return Ok(());
    }
    let dir = std::env::current_exe()?.parent().unwrap().to_path_buf();
    for sub in ["Flags", "Sounds"] {
        std::fs::create_dir_all(dir.join(sub))?;
    }
    let s = Settings::load(&dir)?;
    let instance = GetModuleHandleW(null());
    TASKBAR.store(
        RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
        Ordering::Relaxed,
    );
    InitCommonControlsEx(&INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_WIN95_CLASSES,
    });
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return Err(io::Error::last_os_error());
    }
    let h = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        class.as_ptr(),
        wide("LayoutFlag").as_ptr(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if h.is_null() {
        return Err(io::Error::last_os_error());
    }
    OWNER.store(h, Ordering::Release);
    let mut app = App {
        dir,
        s,
        h,
        panel: null_mut(),
        flags: flag::Flags::new(h),
        input: Default::default(),
        player: Default::default(),
        foreground: null_mut(),
        values: null_mut(),
        win: null_mut(),
        pid: 0,
        tid: 0,
        paused: false,
        layout: 0,
        lang: "xx".into(),
        preview: None,
        interval: 0,
        ibeam: LoadCursorW(null_mut(), IDC_IBEAM),
        tones: vec![],
        selected: None,
        dirty: false,
    };
    let result = app.run();
    drop(app);
    DestroyWindow(h);
    CloseHandle(mutex);
    result
}
fn main() {
    unsafe {
        if let Err(e) = launch() {
            message(null_mut(), &format!("Ошибка LayoutFlag: {e}"));
        }
    }
}
