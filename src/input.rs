use crate::config::*;
#[cfg(feature = "words")]
use std::collections::HashMap;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
#[cfg(feature = "words")]
use windows::core::{Result as WinResult, BSTR};
#[cfg(feature = "flags")]
use windows::Win32::System::Ole::*;
use windows::Win32::{System::Com::*, UI::Accessibility::*};
#[cfg(feature = "words")]
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ClientToScreen,
    System::Threading::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub unsafe fn path(pid: u32) -> Option<String> {
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
        return None;
    }
    let mut buffer = [0; 4096];
    let mut len = buffer.len() as u32;
    let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len);
    windows_sys::Win32::Foundation::CloseHandle(handle);
    (ok != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]).to_lowercase())
}
pub fn listed(list: &[String], path: &str) -> bool {
    !path.is_empty() && list.iter().any(|entry| entry.to_lowercase() == path)
}
unsafe fn gui(tid: u32) -> GUITHREADINFO {
    let mut g = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    GetGUIThreadInfo(tid, &mut g);
    g
}
#[cfg(feature = "words")]
unsafe fn send(h: HWND, msg: u32, w: usize, l: isize) -> Option<usize> {
    let mut r = 0;
    (SendMessageTimeoutW(
        h,
        msg,
        w,
        l,
        SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT | SMTO_BLOCK,
        35,
        &mut r,
    ) != 0)
        .then_some(r)
}
struct Job {
    win: usize,
    #[cfg(feature = "words")]
    tid: u32,
    pid: u32,
    generation: usize,
    search: bool,
    replace: bool,
    mode: usize,
    #[cfg(feature = "words")]
    map: Arc<HashMap<String, String>>,
}
impl Job {
    unsafe fn active(&self, g: &AtomicUsize) -> bool {
        g.load(Ordering::Acquire) == self.generation && GetForegroundWindow() as usize == self.win
    }
}
#[derive(Clone, Copy)]
struct Field {
    rect: RECT,
    at: Option<POINT>,
}
struct Reply {
    generation: usize,
    field: Option<Field>,
    time: Instant,
}
#[cfg(feature = "words")]
#[derive(Default)]
struct History {
    field: usize,
    len: Option<usize>,
    pos: usize,
}
#[cfg(feature = "words")]
impl History {
    fn grew(&mut self, field: usize, len: usize, pos: usize) -> bool {
        let changed =
            self.field == field && self.len.is_some_and(|last| last < len) && self.pos < pos;
        *self = Self {
            field,
            len: Some(len),
            pos,
        };
        changed
    }
}
#[cfg(feature = "words")]
unsafe fn classic(j: &Job, g: &AtomicUsize, history: &mut History) -> Option<()> {
    let h = gui(j.tid).hwndFocus;
    let mut pid = 0;
    if h.is_null() || GetWindowThreadProcessId(h, &mut pid) != j.tid || pid != j.pid {
        *history = History::default();
        return None;
    }
    let mut class = [0; 96];
    GetClassNameW(h, class.as_mut_ptr(), 96);
    let name = decode(&class).to_ascii_lowercase();
    if (name != "edit" && !name.starts_with("windowsforms10.edit."))
        || GetWindowLongW(h, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) != 0
        || send(h, EM_GETPASSWORDCHAR, 0, 0)? != 0
    {
        *history = History::default();
        return None;
    }
    let len = send(h, WM_GETTEXTLENGTH, 0, 0)?;
    let sel = send(h, EM_GETSEL, 0, 0)?;
    let pos = sel & 65535;
    if !history.grew(h as usize, len, pos) || pos != sel >> 16 || len > 4096 || pos > len || pos < 2
    {
        return None;
    }
    let mut buf = vec![0u16; len + 1];
    if send(h, WM_GETTEXT, len + 1, buf.as_mut_ptr() as isize)? != len {
        return None;
    }
    let prefix = String::from_utf16(&buf[..pos]).ok()?;
    let (before, after) = replacement(&prefix, &j.map)?;
    let start = before.encode_utf16().count();
    let val = wide(&after);
    if !j.active(g)
        || gui(j.tid).hwndFocus != h
        || send(h, EM_GETSEL, 0, 0)? != sel
        || send(h, WM_GETTEXTLENGTH, 0, 0)? != len
    {
        return None;
    }
    send(h, EM_SETSEL, start, pos as isize)?;
    if send(h, EM_GETSEL, 0, 0)? == ((pos << 16) | start) && j.active(g) {
        send(h, EM_REPLACESEL, 1, val.as_ptr() as isize)?;
        history.len = Some(len - pos + start + val.len() - 1);
        history.pos = start + val.len() - 1;
    }
    Some(())
}
#[cfg(feature = "words")]
unsafe fn search(
    j: &Job,
    g: &AtomicUsize,
    history: &mut History,
    api: &IUIAutomation,
    a: &IUIAutomationElement,
) -> WinResult<()> {
    if a.CurrentAutomationId()? != "SearchTextBox"
        || a.CurrentClassName()? != "RichEditBox"
        || a.CurrentIsPassword()?.as_bool()
    {
        *history = History::default();
        return Ok(());
    }
    let vp = a.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)?;
    if vp.CurrentIsReadOnly()?.as_bool() {
        return Ok(());
    }
    let raw = vp.CurrentValue()?;
    let n = raw.len();
    if !history.grew(j.win, n, n) || n > 256 {
        return Ok(());
    }
    let text = raw.to_string();
    let Some((prefix, sub)) = replacement(&text, &j.map) else {
        return Ok(());
    };
    let value = BSTR::from(format!("{prefix}{sub}"));
    if j.active(g)
        && api.CompareElements(a, &api.GetFocusedElement()?)?.as_bool()
        && vp.CurrentValue()? == raw
        && j.active(g)
    {
        vp.SetValue(&value)?;
        history.len = Some(value.len());
        history.pos = value.len();
        if j.active(g) && vp.CurrentValue()? == value && a.CurrentHasKeyboardFocus()?.as_bool() {
            let range = a
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?
                .DocumentRange()?;
            range.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                &range,
                TextPatternRangeEndpoint_End,
            )?;
            range.Select()?;
        }
    }
    Ok(())
}
#[cfg(feature = "flags")]
unsafe fn caret(range: &IUIAutomationTextRange) -> Option<POINT> {
    let arr = range.GetBoundingRectangles().ok()?;
    if arr.is_null() {
        return None;
    }
    let mut coords = [0f64; 4];
    let result = (|| {
        if SafeArrayGetDim(arr) != 1
            || SafeArrayGetElemsize(arr) != 8
            || SafeArrayGetUBound(arr, 1).ok()? < 3
        {
            return None;
        }
        for (i, c) in coords.iter_mut().enumerate() {
            SafeArrayGetElement(arr, &(i as i32), (c as *mut f64).cast()).ok()?;
        }
        Some(POINT {
            x: coords[0] as i32,
            y: (coords[1] + coords[3] / 2.) as i32,
        })
    })();
    let _ = SafeArrayDestroy(arr);
    result
}
#[cfg(feature = "flags")]
unsafe fn field(a: &IUIAutomationElement) -> Option<Field> {
    let ty = a.CurrentControlType().ok()?;
    if (ty != UIA_EditControlTypeId && ty != UIA_DocumentControlTypeId)
        || !a.CurrentIsEnabled().ok()?.as_bool()
    {
        return None;
    }
    let value = a
        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        .ok();
    if let Some(v) = &value {
        if v.CurrentIsReadOnly().ok()?.as_bool() {
            return None;
        }
    }
    let r = a.CurrentBoundingRectangle().ok()?;
    let rect = RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let mut at = None;
    if let Ok(tp) = a.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
        if let Ok(range) = tp.GetSelection().and_then(|sel| sel.GetElement(0)) {
            if let Ok(attr) = range.GetAttributeValue(UIA_IsReadOnlyAttributeId) {
                if bool::try_from(&attr).unwrap_or(false) {
                    return None;
                }
            }
            at = caret(&range);
        }
    } else if ty == UIA_DocumentControlTypeId {
        return None;
    }
    Some(Field { rect, at })
}
unsafe fn work(rx: mpsc::Receiver<Job>, tx: mpsc::Sender<Reply>, gen: Arc<AtomicUsize>) {
    let ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
    let mut api: Option<IUIAutomation> = None;
    #[cfg(feature = "words")]
    let mut history = History::default();
    #[cfg(feature = "words")]
    let mut last = 0;
    while let Ok(j) = rx.recv() {
        #[cfg(feature = "words")]
        if last != j.generation {
            history = History::default();
            last = j.generation;
        }
        #[cfg(feature = "flags")]
        let mut focus = None;
        #[cfg(not(feature = "flags"))]
        let focus = None;
        if j.active(&gen) {
            #[cfg(feature = "words")]
            if j.replace && !j.search {
                classic(&j, &gen, &mut history);
            }
            if j.mode != 0 || (j.search && j.replace) {
                if api.is_none() {
                    api = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
                }
                if let Some(ui) = &api {
                    if let Ok(a) = ui.GetFocusedElement() {
                        if a.CurrentProcessId().ok() == Some(j.pid as i32)
                            && a.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
                        {
                            #[cfg(feature = "words")]
                            if j.replace && j.search {
                                let _ = search(&j, &gen, &mut history, ui, &a);
                            }
                            #[cfg(feature = "flags")]
                            if j.mode != 0 {
                                focus = field(&a);
                            }
                        }
                    }
                }
            }
        }
        if tx
            .send(Reply {
                generation: j.generation,
                field: focus,
                time: Instant::now(),
            })
            .is_err()
        {
            break;
        }
    }
    drop(api);
    if ok {
        CoUninitialize();
    }
}
#[derive(Default)]
pub struct Input {
    channel: Option<(mpsc::SyncSender<Job>, mpsc::Receiver<Reply>)>,
    busy: bool,
    focus: Option<Reply>,
    gen: Arc<AtomicUsize>,
    last: Option<Instant>,
    stamp: u32,
    changed: bool,
    pub allowed: bool,
    search: bool,
}
impl Input {
    pub fn reset(&mut self) {
        self.gen.fetch_add(1, Ordering::Release);
        self.focus = None;
        self.last = None;
        self.allowed = false;
        self.changed = false;
    }
    #[cfg(feature = "words")]
    pub fn select(&mut self, s: &Settings, path: &str) {
        self.reset();
        self.allowed = s.replace && listed(&s.apps, path);
        self.search = path == search_path().to_lowercase();
    }
    #[cfg(feature = "words")]
    pub fn dirty(&mut self) {
        self.changed = true;
    }
    pub unsafe fn tick(
        &mut self,
        win: HWND,
        tid: u32,
        pid: u32,
        s: &Settings,
        mouse: POINT,
    ) -> Option<POINT> {
        let generation = self.gen.load(Ordering::Acquire);
        let mut native = None;
        if cfg!(feature = "flags") && (s.mode == 1 || s.mode == 2) {
            let info = gui(tid);
            let h = info.hwndCaret;
            if !h.is_null()
                && h == info.hwndFocus
                && GetWindowLongW(h, GWL_STYLE) & ES_READONLY == 0
            {
                let r = info.rcCaret;
                let mut point = POINT {
                    x: r.left,
                    y: (r.top + r.bottom) / 2,
                };
                native = Some(if s.mode == 1 && ClientToScreen(h, &mut point) != 0 {
                    point
                } else {
                    mouse
                });
            }
        }
        let mode = if cfg!(feature = "flags") && native.is_none() {
            s.mode
        } else {
            0
        };
        if !self.allowed && mode == 0 {
            return native;
        }
        if self.channel.is_none() {
            let (tx, rx) = mpsc::sync_channel(1);
            let (out, answer) = mpsc::channel();
            let g = self.gen.clone();
            std::thread::Builder::new()
                .name("LayoutFlag.UIA".into())
                .spawn(move || work(rx, out, g))
                .ok()?;
            self.channel = Some((tx, answer));
        }
        let (tx, rx) = self.channel.as_ref()?;
        if let Ok(r) = rx.try_recv() {
            self.busy = false;
            if r.generation == generation {
                self.focus = Some(r);
            }
        }
        let mut li = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            ..Default::default()
        };
        GetLastInputInfo(&mut li);
        let ms = if self.changed || self.stamp != li.dwTime {
            45
        } else if mode != 0 {
            165
        } else {
            320
        };
        if !self.busy
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(ms))
        {
            self.busy = tx
                .try_send(Job {
                    win: win as usize,
                    #[cfg(feature = "words")]
                    tid,
                    pid,
                    generation,
                    mode,
                    replace: self.allowed,
                    search: self.search,
                    #[cfg(feature = "words")]
                    map: s.lookup.clone(),
                })
                .is_ok();
            self.last = Some(Instant::now());
            self.stamp = li.dwTime;
            self.changed = false;
        }
        if native.is_some() || mode == 0 {
            return native;
        }
        let r = self.focus.as_ref()?;
        if r.time.elapsed() > Duration::from_millis(650) {
            return None;
        }
        let f = r.field?;
        match mode {
            1 => Some(f.at.unwrap_or(mouse)),
            2 => Some(mouse),
            3 if mouse.x >= f.rect.left
                && mouse.x < f.rect.right
                && mouse.y >= f.rect.top
                && mouse.y < f.rect.bottom =>
            {
                Some(mouse)
            }
            _ => None,
        }
    }
}
