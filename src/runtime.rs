#[cfg(feature = "flags")]
use crate::{audio, flag};
use crate::{config, input};
#[cfg(not(feature = "gui"))]
#[path = "cli.rs"]
pub mod cli;
#[cfg(feature = "gui")]
#[path = "panel.rs"]
mod panel;
use config::*;
#[cfg(feature = "flags")]
use std::time::{Duration, Instant};
use std::{
    io,
    path::PathBuf,
    ptr::{null, null_mut},
    sync::atomic::{AtomicPtr, Ordering},
};
#[cfg(feature = "gui")]
use windows_sys::Win32::UI::Controls::*;
#[cfg(feature = "flags")]
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

fn startup_conflict(edition: &str) -> Option<&'static str> {
    [
        "LayoutFlag",
        "LayoutFlag-Full",
        "LayoutFlag-Flags",
        "LayoutFlag-Words",
    ]
    .into_iter()
    .find(|&other| {
        other != edition
            && !matches!(
                (edition, other),
                ("LayoutFlag-Flags", "LayoutFlag-Words") | ("LayoutFlag-Words", "LayoutFlag-Flags")
            )
            && reg_get(RUN, other).is_some()
    })
}
const FOREGROUND: u32 = WM_APP + 1;
#[cfg(feature = "gui")]
const CONTROL: u32 = WM_APP + 2;
#[cfg(feature = "flags")]
const PREVIEW: u32 = WM_APP + 3;
#[cfg(feature = "flags")]
const RESTART: u32 = WM_APP + 4;
#[cfg(feature = "flags")]
const CONTEXT: u32 = WM_APP + 5;
#[cfg(feature = "flags")]
const MIXER: u32 = WM_APP + 17;
const TEXT_CHANGED: u32 = WM_APP + 6;
const FIELD_CHANGED: u32 = WM_APP + 16;
const EXIT: u32 = WM_APP + 7;
#[cfg(feature = "gui")]
const OPEN: u32 = WM_APP + 8;
#[cfg(feature = "gui")]
const ROW: u32 = WM_APP + 9;
#[cfg(feature = "gui")]
const TOGGLE_MODE: u32 = WM_APP + 11;
#[cfg(not(feature = "gui"))]
const RELOAD: u32 = WM_APP + 12;
#[cfg(not(feature = "gui"))]
use std::sync::atomic::AtomicUsize;
#[cfg(not(feature = "gui"))]
const QUERY_REV: u32 = WM_APP + 13;
#[cfg(not(feature = "gui"))]
const QUERY_HASH: u32 = WM_APP + 14;
#[cfg(not(feature = "gui"))]
const QUERY_ERR: u32 = WM_APP + 15;
#[cfg(not(feature = "gui"))]
static REV: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(feature = "gui"))]
static HASH: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(feature = "gui"))]
static ERR: AtomicUsize = AtomicUsize::new(0);
#[cfg(not(feature = "gui"))]
fn applied(s: &Settings, failed: bool) {
    let status = if failed { 2 } else { 0 };
    #[cfg(feature = "words")]
    let status = if !failed && s.dictionary_error.is_some() {
        1
    } else {
        status
    };
    HASH.store(s.revision() as usize, Ordering::Relaxed);
    ERR.store(status, Ordering::Relaxed);
    REV.fetch_add(1, Ordering::Release);
}
static OWNER: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(null_mut());
#[cfg(feature = "flags")]
static TASKBAR: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
unsafe fn post(msg: u32, w: usize, l: isize) {
    let h = OWNER.load(Ordering::Acquire);
    if !h.is_null() {
        PostMessageW(h, msg, w, l);
    }
}
static PENDING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn event_bit(id: u32) -> u32 {
    match id {
        FOREGROUND => 1,
        FIELD_CHANGED => 2,
        TEXT_CHANGED => 4,
        _ => 0,
    }
}
#[cfg(feature = "flags")]
fn interval(active: bool, visible: bool, animated: bool, busy: bool) -> u32 {
    if animated || busy || (visible && active) {
        32
    } else if active {
        65
    } else {
        120
    }
}
#[cfg(all(test, feature = "flags"))]
#[test]
fn idle_and_event_bursts() {
    assert_eq!(interval(false, true, false, false), 120);
    assert_eq!(interval(true, false, false, false), 65);
    for (a, v, p, b) in [
        (true, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        assert_eq!(interval(a, v, p, b), 32);
    }
    let mask = std::sync::atomic::AtomicU32::new(0);
    for _ in 0..2 {
        let mut count = 0;
        for _ in 0..1000 {
            for id in [FOREGROUND, FIELD_CHANGED, TEXT_CHANGED] {
                let bit = event_bit(id);
                if mask.fetch_or(bit, Ordering::AcqRel) & bit == 0 {
                    count += 1;
                }
            }
        }
        assert_eq!(count, 3);
        mask.store(0, Ordering::Release);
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
    let id = if kind == EVENT_SYSTEM_FOREGROUND {
        FOREGROUND
    } else if kind == EVENT_OBJECT_FOCUS {
        FIELD_CHANGED
    } else {
        TEXT_CHANGED
    };
    let bit = event_bit(id);
    if PENDING.fetch_or(bit, Ordering::AcqRel) & bit == 0 {
        let h = OWNER.load(Ordering::Acquire);
        if h.is_null() || PostMessageW(h, id, 0, 0) == 0 {
            PENDING.fetch_and(!bit, Ordering::Release);
        }
    }
}
// Modal loops dispatch owner messages directly. Replay only idempotent,
// payload-free commands after returning to the outer loop.
const DEFERRED_IDS: &[u32] = &[
    EXIT,
    FOREGROUND,
    #[cfg(not(feature = "gui"))]
    RELOAD,
    #[cfg(feature = "flags")]
    RESTART,
    #[cfg(feature = "gui")]
    OPEN,
    #[cfg(feature = "flags")]
    FIELD_CHANGED,
    #[cfg(feature = "words")]
    TEXT_CHANGED,
];
static DEFERRED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn take_deferred(bits: &std::sync::atomic::AtomicU32) -> Option<u32> {
    let mask = bits
        .try_update(Ordering::AcqRel, Ordering::Acquire, |v| {
            v.checked_sub(1).map(|n| v & n)
        })
        .ok()?;
    DEFERRED_IDS.get(mask.trailing_zeros() as usize).copied()
}
#[test]
fn modal_replay() {
    let bits = std::sync::atomic::AtomicU32::new(0);
    for i in (0..DEFERRED_IDS.len()).rev() {
        for _ in 0..3 {
            bits.fetch_or(1 << i, Ordering::Release);
        }
    }
    for id in DEFERRED_IDS {
        assert_eq!(take_deferred(&bits), Some(*id));
    }
    assert_eq!(take_deferred(&bits), None);
}
unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    if let Some(i) = DEFERRED_IDS.iter().position(|&id| id == msg) {
        if DEFERRED.fetch_or(1 << i, Ordering::Release) == 0 {
            PostMessageW(h, WM_NULL, 0, 0);
        }
        return 0;
    }
    match msg {
        #[cfg(not(feature = "gui"))]
        QUERY_REV => REV.load(Ordering::Acquire) as isize,
        #[cfg(not(feature = "gui"))]
        QUERY_HASH => HASH.load(Ordering::Relaxed) as isize,
        #[cfg(not(feature = "gui"))]
        QUERY_ERR => ERR.load(Ordering::Relaxed) as isize,
        #[cfg(feature = "flags")]
        flag::TRAY => {
            match l as u32 {
                #[cfg(feature = "gui")]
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
        #[cfg(feature = "flags")]
        _ if msg == TASKBAR.load(Ordering::Relaxed) && msg != 0 => {
            post(RESTART, 0, 0);
            0
        }
        _ => DefWindowProcW(h, msg, w, l),
    }
}
#[cfg(feature = "flags")]
unsafe fn message(h: HWND, s: &str) {
    #[cfg(test)]
    panic!("unexpected modal dialog: {h:?} {s}");
    #[cfg(not(test))]
    MessageBoxW(
        h,
        wide(s).as_ptr(),
        wide("LayoutFlag").as_ptr(),
        MB_OK | MB_ICONINFORMATION,
    );
}
#[cfg(all(test, feature = "gui"))]
#[test]
fn paused_save_retry() {
    use std::fs;
    unsafe {
        let dir = PathBuf::from(format!("target/paused-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let mut app = make_app(dir.clone(), Settings::start(&dir).unwrap(), null_mut());
        let path = dir.join("LayoutFlag.ini");
        let original = fs::read(&path).unwrap();
        app.s.gap = 94;
        app.dirty = true;
        app.paused = true;
        fs::write(&path, "Gap=19").unwrap();
        app.flush();
        assert!(app.dirty && app.deferred_error);
        assert_eq!(fs::read_to_string(&path).unwrap(), "Gap=19");
        fs::write(&path, original).unwrap();
        app.flush();
        assert!(app.dirty && app.deferred_error);
        app.paused = false;
        app.flush();
        assert!(!app.dirty && !app.deferred_error);
        assert_eq!(Settings::load(&dir).unwrap().gap, 94);
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }
}
#[cfg(feature = "flags")]
fn tray_window(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "#32768"
    )
}
#[cfg(feature = "flags")]
unsafe fn menu_active(tid: u32) -> bool {
    let g = input::gui(tid);
    g.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE) != 0
        || !g.hwndMenuOwner.is_null()
}
// The foreground thread may have its own layout. Keep the sound baseline
// separate from the icon so changing focus never requires redrawing it.
#[cfg(feature = "flags")]
#[derive(Default)]
struct LayoutSound {
    transient: bool,
    returned: Option<Instant>,
    language: Option<u16>,
    focused_at: Option<Instant>,
}
#[cfg(feature = "flags")]
impl LayoutSound {
    // Keep the last application icon while the shell owns focus. Windows
    // can restore the application's HKL a few frames after the menu closes.
    fn accept(&mut self, temporary: bool, now: Instant) -> bool {
        if temporary {
            self.transient = true;
            self.returned = None;
            self.focus(now);
            return false;
        }
        if self.transient {
            if now.duration_since(*self.returned.get_or_insert(now)) < Duration::from_millis(150) {
                return false;
            }
            self.transient = false;
            self.returned = None;
        }
        true
    }
    fn focus(&mut self, now: Instant) {
        self.language = None;
        self.focused_at = Some(now);
    }
    fn changed(&mut self, id: usize, now: Instant) -> bool {
        if id == 0 {
            self.language = None;
            return false;
        }
        let language = id as u16;
        let previous = self.language.replace(language);
        // Windows can restore a window's input language just after activation.
        previous.is_some_and(|old| old != language)
            && self
                .focused_at
                .is_some_and(|t| now.duration_since(t) >= Duration::from_millis(100))
    }
}
#[cfg(all(test, feature = "flags"))]
#[test]
fn tray_menu_never_commits_temporary_layout() {
    for class in [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "NotifyIconOverflowWindow",
        "TopLevelWindowForOverflowXamlIsland",
        "#32768",
    ] {
        assert!(tray_window(class));
    }
    assert!(!tray_window("CabinetWClass"));
    let mut state = LayoutSound::default();
    let start = Instant::now();
    state.focus(start);
    let (ru, en) = (0x04190419, 0x04090409);
    let mut icon = ru;
    assert!(!state.changed(ru, start));
    for (ms, menu, id) in [
        (500, true, en),
        (1100, true, en),
        (1150, false, en),
        (1280, false, en),
        (1310, false, ru),
    ] {
        let now = start + Duration::from_millis(ms);
        if state.accept(menu, now) {
            icon = id;
            assert!(!state.changed(id, now));
        }
        assert_eq!(icon, ru);
    }
    assert!(state.changed(en, start + Duration::from_millis(1400)));
}
#[cfg(all(test, feature = "flags"))]
#[test]
fn sound_follows_language_in_one_window() {
    let mut sound = LayoutSound::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    let (en, ru) = (0x04090409, 0x04190419);
    sound.focus(at(0));
    assert!(!sound.changed(en, at(0)));
    assert!(sound.changed(ru, at(400)));
    assert!(!sound.changed(ru, at(430)));
    sound.focus(at(500)); // Desktop on another monitor, different layout
    assert!(!sound.changed(en, at(500)));
    sound.focus(at(600)); // Return, then Windows restores the input language
    assert!(!sound.changed(en, at(600)));
    assert!(!sound.changed(ru, at(665)));
    assert!(!sound.changed(ru, at(750)));
    assert!(!sound.changed(0x00010419, at(800)));
    assert!(sound.changed(en, at(900)));
    assert!(!sound.changed(0, at(1000)));
    assert!(!sound.changed(ru, at(1200)));
    sound.focus(at(1300));
    assert!(!sound.changed(en, at(1600)));
    assert!(sound.changed(ru, at(1650)));
}
struct App {
    dir: PathBuf,
    s: Settings,
    h: HWND,
    #[cfg(feature = "gui")]
    panel: HWND,
    #[cfg(feature = "flags")]
    flags: flag::Flags,
    input: input::Input,
    #[cfg(feature = "flags")]
    player: audio::Player,
    foreground: HWINEVENTHOOK,
    values: HWINEVENTHOOK,
    field_hook: HWINEVENTHOOK,
    win: HWND,
    iconic: bool,
    pid: u32,
    tid: u32,
    paused: bool,
    #[cfg(feature = "flags")]
    layout: usize,
    #[cfg(feature = "flags")]
    layout_sound: LayoutSound,
    #[cfg(feature = "flags")]
    tray_focus: bool,
    #[cfg(feature = "flags")]
    lang: String,
    #[cfg(feature = "flags")]
    preview: Option<Instant>,
    interval: u32,
    #[cfg(feature = "flags")]
    ibeam: HCURSOR,
    #[cfg(feature = "gui")]
    tones: Vec<String>,
    #[cfg(feature = "gui")]
    selected: Option<usize>,
    #[cfg(feature = "gui")]
    dirty: bool,
    #[cfg(feature = "gui")]
    deferred_error: bool,
}
impl App {
    #[cfg(feature = "flags")]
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
            self.s.tray_transparency,
        );
    }
    unsafe fn timer(&mut self, ms: u32) {
        if self.interval != ms {
            KillTimer(self.h, 1);
            if ms > 0 && SetTimer(self.h, 1, ms, None) == 0 {
                self.interval = 0;
                // The next foreground event calls select() and retries.
                return;
            }
            self.interval = ms;
        }
    }
    #[cfg(feature = "gui")]
    unsafe fn save(&mut self) {
        self.dirty = true;
        if SetTimer(self.h, 2, 350, None) == 0 {
            self.flush();
        }
    }
    #[cfg(feature = "gui")]
    unsafe fn flush(&mut self) {
        KillTimer(self.h, 2);
        if self.paused && self.deferred_error {
            return;
        }
        if self.dirty {
            match crate::storage::lock(&self.dir).and_then(|_guard| self.s.save(&self.dir)) {
                Ok(()) => {
                    self.dirty = false;
                    self.deferred_error = false;
                }
                Err(_) if self.paused => self.deferred_error = true,
                Err(e) => message(self.panel, &format!("Настройки не сохранены: {e}")),
            }
        }
    }
    unsafe fn select(&mut self, win: HWND) {
        #[cfg(feature = "flags")]
        self.layout_sound.focus(Instant::now());
        #[cfg(feature = "flags")]
        {
            let mut class = [0; 64];
            let n = GetClassNameW(win, class.as_mut_ptr(), 64).max(0) as usize;
            self.tray_focus = win == self.h || tray_window(&String::from_utf16_lossy(&class[..n]));
        }
        #[cfg(feature = "flags")]
        self.flags.cancel_pulse();
        self.win = win;
        self.iconic = IsIconic(win) != 0;
        self.pid = 0;
        self.tid = GetWindowThreadProcessId(win, &mut self.pid);
        let path = if (self.s.game && !self.s.games.is_empty())
            || (cfg!(feature = "words")
                && self.s.enabled
                && self.s.replace
                && !self.s.apps.is_empty())
        {
            input::path(self.pid).unwrap_or_default()
        } else {
            String::new()
        };
        #[cfg(feature = "words")]
        self.input.select(&self.s, &path);
        #[cfg(not(feature = "words"))]
        self.input.reset();
        if !self.values.is_null() {
            UnhookWinEvent(self.values);
            self.values = null_mut();
        }
        if !self.field_hook.is_null() {
            UnhookWinEvent(self.field_hook);
            self.field_hook = null_mut();
        }
        let pause = self.s.game && !self.iconic && input::listed(&self.s.games, &path);
        #[cfg(feature = "flags")]
        self.player.mixer(!pause && self.s.enabled && self.s.sound);
        if pause != self.paused {
            self.paused = pause;
            #[cfg(feature = "gui")]
            if !pause && self.deferred_error {
                self.deferred_error = false;
                self.flush();
            }
            #[cfg(feature = "flags")]
            {
                self.layout = 0;
                self.player.stop();
                self.preview = None;
                self.tray(false);
            }
        }
        if pause {
            self.timer(0);
            #[cfg(feature = "flags")]
            self.flags.display(None, &self.s);
            #[cfg(feature = "gui")]
            self.flush();
            return;
        }
        #[cfg(feature = "flags")]
        if self.s.enabled && self.s.mode != 0 && self.pid != 0 {
            self.field_hook = SetWinEventHook(
                EVENT_OBJECT_FOCUS,
                EVENT_OBJECT_FOCUS,
                null_mut(),
                Some(event),
                self.pid,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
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
        #[cfg(feature = "flags")]
        self.timer(if self.s.enabled { 32 } else { 200 });
        #[cfg(not(feature = "flags"))]
        self.timer(if self.s.enabled && self.input.allowed {
            50
        } else {
            0
        });
    }
    #[cfg(not(feature = "flags"))]
    unsafe fn tick(&mut self) {
        let win = GetForegroundWindow();
        if win != self.win {
            self.select(win);
        }
        if self.paused || !self.s.enabled || !self.input.allowed || self.tid == 0 {
            return;
        }
        self.input
            .tick(win, self.tid, self.pid, &self.s, POINT::default());
    }
    #[cfg(feature = "flags")]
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
        let sample = id != self.layout
            || self.layout_sound.language.is_none()
            || self.layout_sound.transient;
        if sample
            && (GetForegroundWindow() != win
                || !self
                    .layout_sound
                    .accept(self.tray_focus || menu_active(self.tid), Instant::now()))
        {
            self.flags.cancel_pulse();
            self.flags.display(None, &self.s);
            self.timer(if self.layout_sound.returned.is_some() {
                32
            } else {
                120
            });
            return;
        }
        let changed = (id == 0 || id != self.layout || self.layout_sound.language.is_none())
            && self.layout_sound.changed(id, Instant::now())
            && self.s.enabled
            && GetForegroundWindow() == win;
        if id != 0 && id != self.layout {
            self.layout = id;
            self.lang = flag::language(id as u16);
            self.tray(false);
        }
        if changed {
            self.flags.pulse();
            if self.s.sound {
                let _ = self.player.language(&self.dir, &self.s, &self.lang);
            }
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
        if !preview {
            self.preview = None;
        }
        let p = if visible && (preview || (self.s.mode == 0 && c.hCursor == self.ibeam)) {
            Some(c.ptScreenPos)
        } else {
            at
        };
        self.flags.display(p, &self.s);
        let mut li = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let active = GetLastInputInfo(&mut li) == 0
            || windows_sys::Win32::System::SystemInformation::GetTickCount()
                .wrapping_sub(li.dwTime)
                < 2500;
        self.timer(interval(
            active,
            p.is_some(),
            preview || self.flags.pulsing(),
            self.input.waiting(),
        ));
    }
    #[cfg(feature = "flags")]
    unsafe fn menu(&mut self) {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        #[cfg(feature = "gui")]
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
        #[cfg(not(feature = "gui"))]
        let actions = cli::tray_items(self.s.enabled);
        #[cfg(not(feature = "gui"))]
        for (i, (text, _)) in actions.iter().enumerate() {
            AppendMenuW(m, MF_STRING, i + 1, wide(text).as_ptr());
        }
        InsertMenuW(
            m,
            1,
            MF_BYPOSITION | MF_STRING,
            MIXER as usize,
            wide("Микшер громкости Windows").as_ptr(),
        );
        self.layout_sound.accept(true, Instant::now());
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
        if id == MIXER as i32 {
            post(WM_NULL, 0, 0);
            if windows_sys::Win32::UI::Shell::ShellExecuteW(
                self.h,
                null(),
                wide("ms-settings:apps-volume").as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
                <= 32
            {
                message(self.h, "Не удалось открыть микшер громкости Windows");
            }
            return;
        }
        #[cfg(feature = "gui")]
        if id != 0 {
            post(id as u32, 0, 0);
        }
        post(WM_NULL, 0, 0);
        #[cfg(not(feature = "gui"))]
        if let Some((_, action)) = actions.get((id as usize).wrapping_sub(1)) {
            if let Err(e) = cli::tray_action(*action, &self.dir) {
                message(self.h, &e.to_string());
            }
        }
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
        #[cfg(feature = "flags")]
        if self.layout == 0 {
            self.tray(false);
        }
        #[cfg(feature = "gui")]
        if std::env::args_os().any(|a| a == "--settings") {
            post(OPEN, 0, 0);
        }
        #[cfg(not(feature = "gui"))]
        applied(&self.s, false);
        let mut msg = MSG::default();
        loop {
            if let Some(message) = take_deferred(&DEFERRED) {
                msg = MSG {
                    hwnd: self.h,
                    message,
                    ..Default::default()
                };
            } else if GetMessageW(&mut msg, null_mut(), 0, 0) <= 0 {
                break;
            }
            if msg.hwnd == self.h {
                let bit = event_bit(msg.message);
                if bit != 0 {
                    PENDING.fetch_and(!bit, Ordering::AcqRel);
                }
                match msg.message {
                    WM_TIMER if msg.wParam == 1 => self.tick(),
                    #[cfg(feature = "gui")]
                    WM_TIMER if msg.wParam == 2 => self.flush(),
                    FOREGROUND => {
                        let win = GetForegroundWindow();
                        if win != self.win
                            || self.iconic != (IsIconic(win) != 0)
                            || self.tid == 0
                            || (!self.paused && self.interval == 0)
                        {
                            self.select(win);
                        }
                        self.tick();
                    }
                    #[cfg(feature = "flags")]
                    FIELD_CHANGED => {
                        self.input.focus_event(Instant::now());
                        if !self.paused && self.s.enabled && self.interval > 32 {
                            self.timer(32);
                        }
                    }
                    #[cfg(feature = "words")]
                    TEXT_CHANGED => self.input.dirty(),
                    #[cfg(feature = "flags")]
                    RESTART => self.tray(true),
                    #[cfg(feature = "flags")]
                    CONTEXT => self.menu(),
                    EXIT => break,
                    #[cfg(not(feature = "gui"))]
                    RELOAD => {
                        self.input.reset();
                        if let Ok(s) = crate::storage::lock(&self.dir)
                            .and_then(|_g| self.s.refreshed(&self.dir))
                        {
                            self.s = s;
                            #[cfg(feature = "flags")]
                            {
                                self.flags.reload(&self.dir);
                                self.player.reload(&self.dir);
                                self.tray(false);
                            }
                            self.select(GetForegroundWindow());
                            self.tick();
                            applied(&self.s, false);
                        } else {
                            self.s.replace = false;
                            applied(&self.s, true);
                        }
                    }
                    #[cfg(all(feature = "flags", not(feature = "gui")))]
                    PREVIEW => {
                        if !self.paused {
                            self.preview = Some(Instant::now());
                            self.tick();
                        }
                    }
                    #[cfg(feature = "gui")]
                    OPEN => {
                        if let Err(e) = self.open() {
                            message(self.h, &e.to_string());
                        }
                    }
                    #[cfg(feature = "gui")]
                    TOGGLE_MODE => {
                        self.s.enabled = !self.s.enabled;
                        self.player.stop();
                        self.select(GetForegroundWindow());
                        self.tray(false);
                        self.tick();
                        self.save();
                        self.flush();
                    }
                    #[cfg(feature = "gui")]
                    PREVIEW => {
                        self.slider(msg.wParam as i32);
                        if msg.lParam == TB_ENDTRACK as isize {
                            self.flush();
                        }
                    }
                    #[cfg(feature = "gui")]
                    ROW => self.load_row(),
                    #[cfg(feature = "gui")]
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
            } else {
                #[cfg(feature = "gui")]
                if !self.panel.is_null() && IsDialogMessageW(self.panel, &msg) != 0 {
                    continue;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        #[cfg(feature = "gui")]
        {
            self.paused = false;
            self.flush();
        }
        Ok(())
    }
}
impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            self.input.reset();
            for hook in [self.foreground, self.values, self.field_hook] {
                if !hook.is_null() {
                    UnhookWinEvent(hook);
                }
            }
            #[cfg(feature = "gui")]
            if !self.panel.is_null() {
                DestroyWindow(self.panel);
            }
            OWNER.store(null_mut(), Ordering::Release);
            DEFERRED.store(0, Ordering::Release);
            PENDING.store(0, Ordering::Release);
        }
    }
}
fn same_executable(h: HWND) -> io::Result<bool> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        let path = input::path(pid).ok_or_else(|| error("Не удалось проверить путь процесса"))?;
        let mut current = 0;
        GetWindowThreadProcessId(h, &mut current);
        Ok(current == pid && path == std::env::current_exe()?.to_string_lossy().to_lowercase())
    }
}
struct InstanceLock(HANDLE);
impl Drop for InstanceLock {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
unsafe fn launch() -> io::Result<()> {
    #[cfg(not(feature = "gui"))]
    let class = wide(env!("EDITION"));
    #[cfg(feature = "gui")]
    let class = wide("LayoutFlag.Rust.Window");
    #[cfg(feature = "gui")]
    let mutex = CreateMutexW(null(), 0, wide("Local\\LayoutFlag.Portable").as_ptr());
    #[cfg(feature = "gui")]
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    #[cfg(feature = "gui")]
    let _primary = InstanceLock(mutex);
    #[cfg(feature = "gui")]
    if GetLastError() == ERROR_ALREADY_EXISTS {
        let mut h = FindWindowW(class.as_ptr(), null());
        for _ in 0..20 {
            if !h.is_null() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            h = FindWindowW(class.as_ptr(), null());
        }
        if !h.is_null() && same_executable(h)? {
            PostMessageW(h, OPEN, 0, 0);
        } else {
            message(
                null_mut(),
                "Уже запущена другая копия LayoutFlag. Закройте её перед запуском этой версии.",
            );
        }
        return Ok(());
    }
    #[cfg(not(feature = "gui"))]
    if !FindWindowW(wide("LayoutFlag.Rust.Window").as_ptr(), null()).is_null() {
        return Err(error("Закройте LayoutFlag через трей"));
    }
    let mut locks = Vec::with_capacity(2);
    for (enabled, name) in [
        (cfg!(feature = "flags"), "Local\\LayoutFlag.Flags"),
        (cfg!(feature = "words"), "Local\\LayoutFlag.Words"),
    ] {
        if enabled {
            // Held until the resident process exits. Full/GUI reserve both engines.
            let lock = CreateMutexW(null(), 0, wide(name).as_ptr());
            if lock.is_null() {
                return Err(io::Error::last_os_error());
            }
            let exists = GetLastError() == ERROR_ALREADY_EXISTS;
            locks.push(InstanceLock(lock));
            if exists {
                return Err(error("Компонент уже запущен"));
            }
        }
    }
    let dir = std::env::current_exe()?.parent().unwrap().to_path_buf();
    #[cfg(feature = "flags")]
    for sub in ["Flags", "Sounds"] {
        std::fs::create_dir_all(dir.join(sub))?;
    }
    let s = Settings::start(&dir)?;
    run_instance(dir, s, &class)
}
unsafe fn run_instance(dir: PathBuf, s: Settings, class: &[u16]) -> io::Result<()> {
    let instance = GetModuleHandleW(null());
    #[cfg(feature = "flags")]
    TASKBAR.store(
        RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
        Ordering::Relaxed,
    );
    #[cfg(feature = "gui")]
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
    let mut app = make_app(dir, s, h);
    #[cfg(feature = "flags")]
    {
        if app.flags.popup.is_null() {
            return Err(io::Error::last_os_error());
        }
    }
    let result = app.run();
    drop(app);
    DestroyWindow(h);
    result
}
unsafe fn make_app(dir: PathBuf, s: Settings, h: HWND) -> App {
    App {
        dir,
        s,
        h,
        #[cfg(feature = "gui")]
        panel: null_mut(),
        #[cfg(feature = "flags")]
        flags: flag::Flags::new(h),
        input: Default::default(),
        #[cfg(feature = "flags")]
        player: Default::default(),
        foreground: null_mut(),
        values: null_mut(),
        field_hook: null_mut(),
        win: null_mut(),
        pid: 0,
        tid: 0,
        paused: false,
        iconic: false,
        #[cfg(feature = "flags")]
        layout: 0,
        #[cfg(feature = "flags")]
        layout_sound: LayoutSound::default(),
        #[cfg(feature = "flags")]
        tray_focus: false,
        #[cfg(feature = "flags")]
        lang: "xx".into(),
        #[cfg(feature = "flags")]
        preview: None,
        interval: 0,
        #[cfg(feature = "flags")]
        ibeam: LoadCursorW(null_mut(), IDC_IBEAM),
        #[cfg(feature = "gui")]
        tones: vec![],
        #[cfg(feature = "gui")]
        selected: None,
        #[cfg(feature = "gui")]
        dirty: false,
        #[cfg(feature = "gui")]
        deferred_error: false,
    }
}
#[cfg(feature = "gui")]
pub fn main() {
    unsafe {
        if let Err(e) = launch() {
            message(null_mut(), &format!("Ошибка LayoutFlag: {e}"));
        }
    }
}
