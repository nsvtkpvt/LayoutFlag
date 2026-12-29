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
pub(super) unsafe fn gui(tid: u32) -> GUITHREADINFO {
    let mut g = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    GetGUIThreadInfo(tid, &mut g);
    g
}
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
    #[cfg(feature = "flags")]
    field_epoch: usize,
    queued: Instant,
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
        self.queued.elapsed() < Duration::from_millis(500) && self.same_target(g)
    }
    #[cfg_attr(not(feature = "words"), inline)]
    unsafe fn same_target(&self, g: &AtomicUsize) -> bool {
        g.load(Ordering::Acquire) == self.generation && GetForegroundWindow() as usize == self.win
    }
}
#[derive(Clone, Copy)]
struct Field {
    rect: RECT,
    at: Option<POINT>,
    hold_until: Option<Instant>,
}
impl Field {
    fn position(self, mode: usize, mouse: POINT, now: Instant) -> Option<POINT> {
        let r = self.rect;
        match mode {
            1 => {
                if let Some(at) = self.at.filter(|_| self.hold_until.is_none_or(|t| now < t)) {
                    return Some(at);
                }
                // Anchor at the field edge. The renderer applies the configured gap.
                checked_point(
                    [
                        r.left as f64,
                        r.top as f64,
                        r.right as f64 - r.left as f64,
                        r.bottom as f64 - r.top as f64,
                    ],
                    r,
                )
            }
            2 => Some(mouse),
            3 if mouse.x >= r.left
                && mouse.x < r.right
                && mouse.y >= r.top
                && mouse.y < r.bottom =>
            {
                Some(mouse)
            }
            _ => None,
        }
    }
}
struct Reply {
    #[cfg(feature = "flags")]
    field_epoch: usize,
    #[cfg(feature = "flags")]
    transient: bool,
    #[cfg(feature = "flags")]
    linked: bool,
    generation: usize,
    field: Option<Field>,
    time: Instant,
}
#[cfg(feature = "words")]
#[derive(Default)]
struct History {
    replaced: bool,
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
            replaced: self.replaced
                && self.field == field
                && self.len == Some(len)
                && self.pos == pos,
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
    edit_field(j, g, history, h, || gui(j.tid).hwndFocus == h)
}
#[cfg(feature = "words")]
unsafe fn fits_edit(h: HWND, before: &[u16], value: &[u16], after: &[u16]) -> bool {
    use windows_sys::Win32::{Foundation::SIZE, Graphics::Gdi::*};
    let len = before.len() + value.len() + after.len();
    if len > send(h, EM_GETLIMITTEXT, 0, 0).unwrap_or(0) {
        return false;
    }
    let style = GetWindowLongW(h, GWL_STYLE);
    if style & ES_AUTOHSCROLL != 0 || (style & ES_MULTILINE != 0 && style & ES_AUTOVSCROLL != 0) {
        return true;
    }
    // A fixed-width single-line Edit can delete the selection before rejecting
    // the insertion. Check the complete line, including text after the caret.
    let mut rect = RECT::default();
    let Some(margins) = send(h, EM_GETMARGINS, 0, 0) else {
        return false;
    };
    let Some(font) = send(h, WM_GETFONT, 0, 0) else {
        return false;
    };
    if GetClientRect(h, &mut rect) == 0 || len > i32::MAX as usize {
        return false;
    }
    let result = [before, value, after].concat();
    let width =
        rect.right - rect.left - (margins & 65535) as i32 - ((margins >> 16) & 65535) as i32;
    let dc = GetDC(h);
    if dc.is_null() {
        return false;
    }
    let old = if font == 0 {
        std::ptr::null_mut()
    } else {
        SelectObject(dc, font as _)
    };
    let mut size = SIZE::default();
    let fits = (font == 0 || !old.is_null())
        && GetTextExtentPoint32W(dc, result.as_ptr(), result.len() as i32, &mut size) != 0
        && size.cx < width;
    if !old.is_null() {
        SelectObject(dc, old);
    }
    ReleaseDC(h, dc);
    fits
}
#[cfg(feature = "words")]
unsafe fn edit_field(
    j: &Job,
    g: &AtomicUsize,
    history: &mut History,
    h: HWND,
    focused: impl Fn() -> bool,
) -> Option<()> {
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
    let previous = history.replaced.then_some(history.pos);
    if !history.grew(h as usize, len, pos) || pos != sel >> 16 || len > 4096 || pos > len || pos < 2
    {
        return None;
    }
    let mut buf = vec![0u16; len + 2];
    if send(h, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize)? != len {
        return None;
    }
    let prefix = String::from_utf16(&buf[..pos]).ok()?;
    if let Some(old) = previous {
        if buf.get(old..pos)?.iter().all(|c| separator(*c)) {
            history.replaced = true;
            return None;
        }
    }
    let (before, after) = replacement(&prefix, &j.map)?;
    let start = before.encode_utf16().count();
    let val = wide(&after);
    if !fits_edit(h, &buf[..start], &val[..val.len() - 1], &buf[pos..len]) {
        return None;
    }
    let mut check = vec![0u16; len + 2];
    if !j.active(g)
        || !focused()
        || send(h, EM_GETSEL, 0, 0)? != sel
        || GetWindowLongW(h, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) != 0
        || send(h, EM_GETPASSWORDCHAR, 0, 0)? != 0
        || send(h, WM_GETTEXT, check.len(), check.as_mut_ptr() as isize)? != len
        || check != buf
        || send(h, EM_GETSEL, 0, 0)? != sel
        || !j.active(g)
        || !focused()
    {
        return None;
    }
    send(h, EM_SETSEL, start, pos as isize)?;
    if send(h, EM_GETSEL, 0, 0)? == ((pos << 16) | start) && focused() {
        if !j.active(g) {
            if GetForegroundWindow() as usize == j.win {
                send(h, EM_SETSEL, pos, pos as isize)?;
            }
            return None;
        }
        send(h, EM_REPLACESEL, 1, val.as_ptr() as isize)?;
        history.replaced = true;
        history.len = Some(len - pos + start + val.len() - 1);
        history.pos = start + val.len() - 1;
    }
    Some(())
}
#[cfg(all(test, feature = "words"))]
#[test]
fn hidden_edit() {
    unsafe {
        use std::ptr::{null, null_mut};
        let gen = AtomicUsize::new(1);
        for (style, selection, focus, expected) in [
            (0, false, true, true),
            (ES_PASSWORD, false, true, false),
            (ES_READONLY, false, true, false),
            (0, true, true, false),
            (0, false, false, false),
        ] {
            let value = "🙂 foo, ";
            let end = value.encode_utf16().count();
            let h = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide(value).as_ptr(),
                WS_POPUP | style as u32,
                0,
                0,
                200,
                30,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            assert!(!h.is_null());
            let job = Job {
                #[cfg(feature = "flags")]
                field_epoch: 0,
                queued: Instant::now(),
                win: GetForegroundWindow() as usize,
                tid: GetCurrentThreadId(),
                pid: GetCurrentProcessId(),
                generation: 1,
                replace: true,
                search: false,
                mode: 0,
                map: Arc::new(HashMap::from([
                    ("foo".into(), "bar".into()),
                    ("bar".into(), "foo".into()),
                ])),
            };
            let mut history = History::default();
            history.grew(h as usize, 0, 0);
            send(h, EM_SETSEL, if selection { 0 } else { end }, end as isize).unwrap();
            let read = || {
                let mut b = [0u16; 64];
                send(h, WM_GETTEXT, b.len(), b.as_mut_ptr() as isize).unwrap();
                decode(&b)
            };
            edit_field(&job, &gen, &mut history, h, || focus);
            if expected {
                assert_eq!(read(), "🙂 bar, ");
                assert_ne!(send(h, EM_UNDO, 0, 0), Some(0));
            }
            assert_eq!(read(), value);
            DestroyWindow(h);
        }
    }
}
#[cfg(all(test, feature = "words"))]
#[test]
fn hidden_edit_limits() {
    unsafe {
        use std::ptr::null_mut;
        let gen = AtomicUsize::new(1);
        for (len, suffix, stale, scroll, limited) in [
            (4095, "", false, true, false),
            (4096, "", false, true, false),
            (4097, "", false, true, false),
            (64, " tail", false, true, false),
            (64, "", true, true, false),
            (4095, "", false, false, false),
            (64, "", false, true, true),
        ] {
            let prefix = "x".repeat(len - 5 - suffix.len());
            let original = format!("{prefix} foo {suffix}");
            let h = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide(&original).as_ptr(),
                WS_POPUP | if scroll { ES_AUTOHSCROLL as u32 } else { 0 },
                0,
                0,
                200,
                30,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!h.is_null());
            let pos = len - suffix.len();
            if limited {
                send(h, EM_SETLIMITTEXT, len, 0).unwrap();
            }
            send(h, EM_SETSEL, pos, pos as isize).unwrap();
            let j = Job {
                #[cfg(feature = "flags")]
                field_epoch: 0,
                queued: Instant::now(),
                win: GetForegroundWindow() as usize,
                tid: GetCurrentThreadId(),
                pid: GetCurrentProcessId(),
                generation: if stale { 0 } else { 1 },
                replace: true,
                search: false,
                mode: 0,
                map: Arc::new(HashMap::from([("foo".into(), "longer".into())])),
            };
            let mut history = History::default();
            history.grew(h as usize, len - 1, pos - 1);
            edit_field(&j, &gen, &mut history, h, || true);
            let mut buf = vec![0; len + 10];
            send(h, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize).unwrap();
            let changed = len <= 4096 && !stale && scroll && !limited;
            assert_eq!(
                decode(&buf),
                if changed {
                    format!("{prefix} longer {suffix}")
                } else {
                    original
                }
            );
            let caret = pos + if changed { 3 } else { 0 };
            assert_eq!(send(h, EM_GETSEL, 0, 0), Some(caret | (caret << 16)));
            DestroyWindow(h);
        }
    }
}
#[cfg(feature = "words")]
fn separator(c: u16) -> bool {
    char::from_u32(c.into()).is_some_and(|c| SEPARATORS.contains(c))
}
#[cfg(feature = "words")]
unsafe fn at_end(a: &IUIAutomationElement, raw: &BSTR) -> WinResult<bool> {
    let pattern = a.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?;
    let ranges = pattern.GetSelection()?;
    if ranges.Length()? != 1 {
        return Ok(false);
    }
    let range = ranges.GetElement(0)?;
    if range.CompareEndpoints(
        TextPatternRangeEndpoint_Start,
        &range,
        TextPatternRangeEndpoint_End,
    )? != 0
    {
        return Ok(false);
    }
    let doc = pattern.DocumentRange()?;
    doc.MoveEndpointByRange(
        TextPatternRangeEndpoint_End,
        &range,
        TextPatternRangeEndpoint_Start,
    )?;
    Ok(doc.GetText(257)? == *raw)
}
#[cfg(feature = "words")]
fn search_growth(history: &mut History, win: usize, raw: &BSTR) -> bool {
    let n = raw.len();
    let previous = history.replaced.then_some(history.pos);
    if !history.grew(win, n, n) || n > 256 {
        return false;
    }
    if let Some(old) = previous {
        if raw[old..].iter().copied().all(separator) {
            history.replaced = true;
            return false;
        }
    }
    true
}
#[cfg(feature = "words")]
#[test]
fn search_boundaries() {
    for n in [255, 256, 257] {
        let mut h = History::default();
        assert!(!search_growth(&mut h, 1, &BSTR::from("x")));
        let raw = BSTR::from(format!("🙂{} ", "x".repeat(n - 3)));
        assert_eq!(search_growth(&mut h, 1, &raw), n <= 256);
        assert!(!search_growth(&mut h, 1, &raw));
        assert!(!search_growth(&mut h, 2, &raw));
    }
    let mut h = History::default();
    search_growth(&mut h, 1, &BSTR::from("x"));
    h.replaced = true;
    for text in ["x ", "x  ", "x   "] {
        assert!(!search_growth(&mut h, 1, &BSTR::from(text)));
    }
    assert!(search_growth(&mut h, 1, &BSTR::from("x   y")));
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
    if !search_growth(history, j.win, &raw) {
        return Ok(());
    }
    let text = raw.to_string();
    let Some((prefix, sub)) = replacement(&text, &j.map) else {
        return Ok(());
    };
    let value = BSTR::from(format!("{prefix}{sub}"));
    if j.active(g)
        && at_end(a, &raw)?
        && !a.CurrentIsPassword()?.as_bool()
        && !vp.CurrentIsReadOnly()?.as_bool()
        && a.CurrentHasKeyboardFocus()?.as_bool()
        && api.CompareElements(a, &api.GetFocusedElement()?)?.as_bool()
        && vp.CurrentValue()? == raw
        && j.active(g)
    {
        vp.SetValue(&value)?;
        history.replaced = true;
        history.len = Some(value.len());
        history.pos = value.len();
        if j.same_target(g) && vp.CurrentValue()? == value && a.CurrentHasKeyboardFocus()?.as_bool()
        {
            let pattern = a.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)?;
            let range = pattern.DocumentRange()?;
            let selection = pattern.GetSelection()?;
            if selection.Length()? != 1 {
                return Ok(());
            }
            let caret = selection.GetElement(0)?;
            if caret.CompareEndpoints(
                TextPatternRangeEndpoint_Start,
                &caret,
                TextPatternRangeEndpoint_End,
            )? != 0
                || caret.CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &range,
                    TextPatternRangeEndpoint_Start,
                )? != 0
            {
                return Ok(());
            }
            range.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                &range,
                TextPatternRangeEndpoint_End,
            )?;
            if j.same_target(g)
                && a.CurrentHasKeyboardFocus()?.as_bool()
                && vp.CurrentValue()? == value
                && j.same_target(g)
            {
                range.Select()?;
            }
        }
    }
    Ok(())
}
fn checked_point([x, y, w, h]: [f64; 4], r: RECT) -> Option<POINT> {
    let mid = y + h / 2.;
    if ![x, y, w, h].iter().all(|n| n.is_finite() && n.abs() < 1e8)
        || w < 0.
        || h <= 0.
        || r.left >= r.right
        || r.top >= r.bottom
        || x < r.left as f64
        || x > r.right as f64
        || mid < r.top as f64
        || mid >= r.bottom as f64
    {
        return None;
    }
    Some(POINT {
        x: x.floor() as i32,
        y: mid.floor() as i32,
    })
}
#[cfg(feature = "flags")]
unsafe fn caret(range: &IUIAutomationTextRange, rect: RECT) -> Option<POINT> {
    let arr = range.GetBoundingRectangles().ok()?;
    if arr.is_null() {
        return None;
    }
    let mut coords = [0f64; 4];
    let result = (|| {
        if SafeArrayGetDim(arr) != 1
            || SafeArrayGetElemsize(arr) != 8
            || SafeArrayGetLBound(arr, 1).ok()? != 0
            || SafeArrayGetUBound(arr, 1).ok()? != 3
        {
            return None;
        }
        for (i, c) in coords.iter_mut().enumerate() {
            SafeArrayGetElement(arr, &(i as i32), (c as *mut f64).cast()).ok()?;
        }
        checked_point(coords, rect)
    })();
    let _ = SafeArrayDestroy(arr);
    result
}
#[cfg(feature = "flags")]
unsafe fn range_readonly(range: &IUIAutomationTextRange) -> Option<bool> {
    range
        .GetAttributeValue(UIA_IsReadOnlyAttributeId)
        .ok()
        .and_then(|v| bool::try_from(&v).ok())
}
#[cfg(feature = "flags")]
fn extended_field(ty: UIA_CONTROLTYPE_ID) -> bool {
    ty == UIA_ComboBoxControlTypeId || ty == UIA_GroupControlTypeId
}
#[cfg(feature = "flags")]
fn allows_range(ty: UIA_CONTROLTYPE_ID, readonly: Option<bool>) -> bool {
    if extended_field(ty) {
        readonly == Some(false)
    } else {
        (ty == UIA_EditControlTypeId || ty == UIA_DocumentControlTypeId) && readonly != Some(true)
    }
}
#[cfg(feature = "flags")]
fn single_insertion(count: Option<i32>, distance: Option<i32>) -> bool {
    count == Some(1) && distance == Some(0)
}
#[cfg(feature = "flags")]
unsafe fn field(
    a: &IUIAutomationElement,
    mode: usize,
    ty: UIA_CONTROLTYPE_ID,
    fresh: bool,
) -> Option<(Field, bool)> {
    let extended = extended_field(ty);
    if (!extended && ty != UIA_EditControlTypeId && ty != UIA_DocumentControlTypeId)
        || !(if fresh {
            a.CachedIsEnabled().or_else(|_| a.CurrentIsEnabled())
        } else {
            a.CurrentIsEnabled()
        })
        .ok()?
        .as_bool()
    {
        return None;
    }
    let value = a
        .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
        .ok();
    if ty == UIA_ComboBoxControlTypeId && value.is_none() {
        return None;
    }
    if let Some(v) = &value {
        if v.CurrentIsReadOnly().ok()?.as_bool() {
            return None;
        }
    }
    let r = if fresh {
        a.CachedBoundingRectangle()
            .or_else(|_| a.CurrentBoundingRectangle())
    } else {
        a.CurrentBoundingRectangle()
    }
    .ok()?;
    let rect = RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    let mut f = Field {
        rect,
        at: None,
        hold_until: None,
    };
    let direct = (mode == 1)
        .then(|| {
            a.GetCurrentPatternAs::<IUIAutomationTextPattern2>(UIA_TextPattern2Id)
                .ok()
        })
        .flatten();
    if let Some(tp) = &direct {
        let mut active = windows::core::BOOL::default();
        if let Ok(range) = tp.GetCaretRange(&mut active) {
            if active.as_bool() {
                let ro = range_readonly(&range);
                if ro == Some(true) {
                    return None;
                }
                if allows_range(ty, ro) {
                    f.at = caret(&range, rect);
                }
                if f.at.is_some() {
                    return Some((f, false));
                }
            }
        }
    }
    let legacy = if direct.is_none() {
        a.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()
    } else {
        None
    };
    let Some(tp) = direct.as_deref().or(legacy.as_ref()) else {
        return (ty == UIA_EditControlTypeId).then_some((f, false));
    };
    if let Ok(sel) = tp.GetSelection() {
        if let Ok(range) = sel.GetElement(0) {
            if !allows_range(ty, range_readonly(&range)) {
                return None;
            }
            if mode == 1
                && single_insertion(
                    sel.Length().ok(),
                    range
                        .CompareEndpoints(
                            TextPatternRangeEndpoint_Start,
                            &range,
                            TextPatternRangeEndpoint_End,
                        )
                        .ok(),
                )
            {
                f.at = caret(&range, rect);
                return Some((f, f.at.is_none()));
            }
            return Some((f, false));
        }
    }
    (!extended).then_some((f, false))
}
unsafe fn automation() -> windows::core::Result<IUIAutomation> {
    use windows::core::Interface;
    let api: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
    let options = api.cast::<IUIAutomation2>()?;
    options.SetConnectionTimeout(500)?;
    options.SetTransactionTimeout(500)?;
    Ok(api)
}
#[test]
fn automation_budget() {
    unsafe {
        use windows::core::Interface;
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
        {
            let api = automation().unwrap();
            let options = api.cast::<IUIAutomation2>().unwrap();
            assert_eq!(options.ConnectionTimeout().unwrap(), 500);
            assert_eq!(options.TransactionTimeout().unwrap(), 500);
        }
        CoUninitialize();
    }
}
#[cfg(feature = "flags")]
fn bridge_gap(field: &mut Field, old: Field, sampled: Instant, now: Instant, same: bool) {
    let a = field.rect;
    let b = old.rect;
    let deadline = sampled + Duration::from_millis(120);
    if same
        && now < deadline
        && (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
    {
        field.at = old.at;
        field.hold_until = Some(deadline);
    }
}
#[cfg(feature = "flags")]
fn suggestion_candidate(ty: UIA_CONTROLTYPE_ID, generation: usize, saved: usize) -> bool {
    generation == saved
        && [
            UIA_ListItemControlTypeId,
            UIA_ListControlTypeId,
            UIA_TreeItemControlTypeId,
            UIA_DataItemControlTypeId,
            UIA_MenuItemControlTypeId,
        ]
        .contains(&ty)
}
#[cfg(feature = "flags")]
struct SuggestionOwner {
    generation: usize,
    element: IUIAutomationElement,
    verified: Instant,
}
#[cfg(feature = "flags")]
fn candidate_alive(saved: usize, current: usize, age: Duration) -> bool {
    saved == current && age < Duration::from_millis(750)
}
// Some providers transfer focus to a different suggestion during every query.
// An owner reference is only a candidate, never sufficient to display a flag.
#[cfg(feature = "flags")]
unsafe fn suggestion_field(
    ui: &IUIAutomation,
    item: &IUIAutomationElement,
    combo: &IUIAutomationElement,
    j: &Job,
) -> Option<Field> {
    if combo.CurrentProcessId().ok()? != j.pid as i32
        || combo.CurrentIsOffscreen().ok()?.as_bool()
        || combo.CurrentIsPassword().ok()?.as_bool()
    {
        return None;
    }
    let ty = combo.CurrentControlType().ok()?;
    if !extended_field(ty) && ty != UIA_EditControlTypeId {
        return None;
    }
    let expanded = combo
        .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
        .ok();
    if let Some(p) = &expanded {
        if p.CurrentExpandCollapseState().ok()? != ExpandCollapseState_Expanded {
            return None;
        }
    }
    let targets = combo.CurrentControllerFor().ok();
    let count = targets
        .as_ref()
        .and_then(|v| v.Length().ok())
        .unwrap_or(0)
        .clamp(0, 6);
    let walker = ui.RawViewWalker().ok()?;
    let mut node = item.clone();
    for depth in 0..=5 {
        if j.queued.elapsed() >= Duration::from_millis(500)
            || node.CurrentProcessId().ok()? != j.pid as i32
        {
            return None;
        }
        let kind = node.CurrentControlType().ok()?;
        if kind == UIA_WindowControlTypeId || kind == UIA_DocumentControlTypeId {
            break;
        }
        if depth > 0
            && kind == ty
            && ty == UIA_ComboBoxControlTypeId
            && expanded.is_some()
            && ui.CompareElements(&node, combo).ok()?.as_bool()
        {
            return field(combo, j.mode, ty, false).map(|(f, _)| f);
        }
        if let Some(controls) = &targets {
            if [
                UIA_ListControlTypeId,
                UIA_TreeControlTypeId,
                UIA_DataGridControlTypeId,
                UIA_MenuControlTypeId,
                UIA_TableControlTypeId,
            ]
            .contains(&kind)
            {
                for i in 0..count {
                    if ui
                        .CompareElements(&node, &controls.GetElement(i).ok()?)
                        .ok()?
                        .as_bool()
                        && !node.CurrentIsOffscreen().ok()?.as_bool()
                    {
                        return field(combo, j.mode, ty, false).map(|(f, _)| f);
                    }
                }
            }
        }
        if depth == 5 {
            break;
        }
        node = walker.GetParentElement(&node).ok()?;
    }
    None
}
#[cfg(all(test, feature = "flags"))]
#[test]
fn suggestions_require_same_window_and_list_item() {
    assert!(suggestion_candidate(UIA_ListItemControlTypeId, 7, 7));
    assert!(!suggestion_candidate(UIA_ListItemControlTypeId, 8, 7));
    assert!(!suggestion_candidate(UIA_DocumentControlTypeId, 7, 7));
    assert!(!suggestion_candidate(UIA_ButtonControlTypeId, 7, 7));
}
unsafe fn focus_cache(ui: &IUIAutomation) -> windows::core::Result<IUIAutomationCacheRequest> {
    let request = ui.CreateCacheRequest()?;
    for property in [
        UIA_ProcessIdPropertyId,
        UIA_HasKeyboardFocusPropertyId,
        UIA_IsPasswordPropertyId,
        UIA_ControlTypePropertyId,
        UIA_IsEnabledPropertyId,
        UIA_BoundingRectanglePropertyId,
        UIA_IsValuePatternAvailablePropertyId,
        UIA_ValueIsReadOnlyPropertyId,
        UIA_ControllerForPropertyId,
        #[cfg(feature = "words")]
        UIA_ClassNamePropertyId,
        #[cfg(feature = "words")]
        UIA_AutomationIdPropertyId,
    ] {
        request.AddProperty(property)?;
    }
    Ok(request)
}
unsafe fn focused(
    ui: &IUIAutomation,
    cache: Option<&IUIAutomationCacheRequest>,
) -> windows::core::Result<IUIAutomationElement> {
    if let Some(req) = cache {
        if let Ok(a) = ui.GetFocusedElementBuildCache(req) {
            return Ok(a);
        }
    }
    ui.GetFocusedElement()
}
unsafe fn work(rx: mpsc::Receiver<Job>, tx: mpsc::Sender<Reply>, gen: Arc<AtomicUsize>) {
    let mut cache = None;
    let ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
    let mut api: Option<IUIAutomation> = None;
    let mut retry = Instant::now();
    #[cfg(feature = "words")]
    let mut history = History::default();
    #[cfg(feature = "words")]
    let mut last = 0;
    #[cfg(feature = "flags")]
    let mut previous: Option<(usize, usize, IUIAutomationElement, Field, Instant)> = None;
    #[cfg(feature = "flags")]
    let mut combo: Option<SuggestionOwner> = None;
    while let Ok(j) = rx.recv() {
        #[cfg(feature = "flags")]
        let mut linked = false;
        #[cfg(feature = "flags")]
        let mut transient = j.mode != 0;
        #[cfg(feature = "flags")]
        if j.mode == 0
            || combo
                .as_ref()
                .is_some_and(|o| !candidate_alive(o.generation, j.generation, o.verified.elapsed()))
        {
            combo = None;
        }
        #[cfg(feature = "flags")]
        let prior = previous.take();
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
                if ok && api.is_none() && Instant::now() >= retry {
                    api = automation().ok();
                    cache = api.as_ref().and_then(|ui| focus_cache(ui).ok());
                    retry = Instant::now() + Duration::from_secs(5);
                }
                if let Some(ui) = &api {
                    if let Ok(a) = focused(ui, cache.as_ref()) {
                        let process = a.CachedProcessId().or_else(|_| a.CurrentProcessId()).ok();
                        #[cfg(feature = "flags")]
                        if process.is_some_and(|p| p != j.pid as i32) {
                            combo = None;
                            transient = false;
                        }
                        if j.active(&gen)
                            && process == Some(j.pid as i32)
                            && a.CachedHasKeyboardFocus()
                                .or_else(|_| a.CurrentHasKeyboardFocus())
                                .is_ok_and(|v| v.as_bool())
                        {
                            #[cfg(feature = "words")]
                            if j.replace
                                && j.search
                                && a.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
                            {
                                let _ = search(&j, &gen, &mut history, ui, &a);
                            }
                            #[cfg(feature = "flags")]
                            if j.mode != 0
                                && !a
                                    .CachedIsPassword()
                                    .or_else(|_| a.CurrentIsPassword())
                                    .is_ok_and(|v| !v.as_bool())
                            {
                                transient = false;
                                combo = None;
                            } else if j.mode != 0 {
                                let ty = a
                                    .CachedControlType()
                                    .or_else(|_| a.CurrentControlType())
                                    .ok();
                                transient = ty.is_none();
                                if let Some((mut f, missing_geometry)) =
                                    ty.and_then(|t| field(&a, j.mode, t, true))
                                {
                                    if missing_geometry {
                                        if let Some((
                                            generation,
                                            epoch,
                                            old_element,
                                            old,
                                            sampled,
                                        )) = prior
                                        {
                                            if generation == j.generation
                                                && epoch == j.field_epoch
                                                && sampled.elapsed() < Duration::from_millis(120)
                                            {
                                                bridge_gap(
                                                    &mut f,
                                                    old,
                                                    sampled,
                                                    Instant::now(),
                                                    ui.CompareElements(&a, &old_element)
                                                        .is_ok_and(|v| v.as_bool()),
                                                );
                                                if f.hold_until.is_some() {
                                                    previous = Some((
                                                        generation,
                                                        epoch,
                                                        old_element,
                                                        old,
                                                        sampled,
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                    let can_suggest = ty == Some(UIA_ComboBoxControlTypeId)
                                        || ((ty == Some(UIA_EditControlTypeId)
                                            || ty == Some(UIA_GroupControlTypeId))
                                            && a.CachedControllerFor()
                                                .or_else(|_| a.CurrentControllerFor())
                                                .and_then(|v| v.Length())
                                                .is_ok_and(|n| n > 0));
                                    if j.active(&gen)
                                        && a.CurrentHasKeyboardFocus().is_ok_and(|v| v.as_bool())
                                    {
                                        linked = can_suggest;
                                        combo = ty
                                            .filter(|&t| {
                                                extended_field(t) || t == UIA_EditControlTypeId
                                            })
                                            .map(|_| SuggestionOwner {
                                                generation: j.generation,
                                                element: a.clone(),
                                                verified: Instant::now(),
                                            });
                                        if f.at.is_some() && f.hold_until.is_none() {
                                            previous =
                                                Some((j.generation, j.field_epoch, a, f, j.queued));
                                        }
                                        focus = Some(f);
                                    }
                                } else if let (Some(ty), Some(owner)) = (ty, combo.as_mut()) {
                                    if suggestion_candidate(ty, j.generation, owner.generation) {
                                        if let Some(f) =
                                            suggestion_field(ui, &a, &owner.element, &j)
                                        {
                                            if j.active(&gen) {
                                                owner.verified = Instant::now();
                                                linked = true;
                                                focus = Some(f);
                                            }
                                        }
                                    } else {
                                        combo = None;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if tx
            .send(Reply {
                #[cfg(feature = "flags")]
                field_epoch: j.field_epoch,
                #[cfg(feature = "flags")]
                transient,
                #[cfg(feature = "flags")]
                linked,
                generation: j.generation,
                field: focus,
                time: Instant::now(),
            })
            .is_err()
        {
            break;
        }
    }
    #[cfg(feature = "flags")]
    drop(previous);
    #[cfg(feature = "flags")]
    drop(combo);
    drop(cache);
    drop(api);
    if ok {
        CoUninitialize();
    }
}
#[derive(Default)]
pub struct Input {
    #[cfg(feature = "flags")]
    field_epoch: usize,
    #[cfg(feature = "flags")]
    native_active: bool,
    #[cfg(feature = "flags")]
    grace: Option<Instant>,
    worker: Option<std::thread::JoinHandle<()>>,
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
impl Drop for Input {
    fn drop(&mut self) {
        self.reset();
        self.channel = None;
        if let Some(worker) = self.worker.take() {
            let start = Instant::now();
            while !worker.is_finished() && start.elapsed() < Duration::from_millis(250) {
                std::thread::sleep(Duration::from_millis(2));
            }
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}
impl Input {
    #[cfg(feature = "flags")]
    pub fn waiting(&self) -> bool {
        self.busy
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
    }
    fn accept(&mut self, r: Reply, generation: usize) {
        #[cfg(feature = "flags")]
        if r.field_epoch != self.field_epoch {
            return;
        }
        #[cfg(feature = "flags")]
        if r.generation == generation && !r.transient && r.field.is_none() {
            self.focus = None;
            self.grace = None;
            return;
        }
        #[cfg(feature = "flags")]
        if r.generation == generation
            && r.transient
            && self.focus.as_ref().is_some_and(|v| v.linked)
        {
            self.grace
                .get_or_insert(Instant::now() + Duration::from_millis(150));
            self.last = None;
            return;
        }
        #[cfg(feature = "flags")]
        if r.linked
            && self.grace.is_some_and(|end| Instant::now() < end)
            && r.generation == generation
            && r.time.elapsed() < Duration::from_millis(120)
            && self.last.is_none()
        {
            // A newer row may already have focus. Recheck immediately, without
            // blanking a verified owner while the new request is in flight.
            self.grace = Some(r.time + Duration::from_millis(150));
            self.focus = Some(r);
            return;
        }
        if r.generation == generation
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(500))
        {
            #[cfg(feature = "flags")]
            {
                self.grace = None;
            }
            self.focus = Some(r);
        }
    }
    #[cfg(feature = "flags")]
    pub fn focus_event(&mut self, now: Instant) {
        if self.focus.as_ref().is_some_and(|r| {
            r.linked
                && r.field.is_some()
                && now.saturating_duration_since(r.time) < Duration::from_millis(650)
        }) && !self.native_active
        {
            self.grace.get_or_insert(now + Duration::from_millis(150));
            self.field_epoch = self.field_epoch.wrapping_add(1);
            self.last = None;
        } else {
            self.field_changed();
        }
    }
    #[cfg(feature = "flags")]
    pub fn field_changed(&mut self) {
        self.grace = None;
        // Discard the outstanding UIA result without resetting word replacement history.
        self.field_epoch = self.field_epoch.wrapping_add(1);
        self.focus = None;
        self.last = None;
    }
    pub fn reset(&mut self) {
        #[cfg(feature = "flags")]
        {
            self.grace = None;
        }
        self.gen.fetch_add(1, Ordering::Release);
        self.focus = None;
        self.last = None;
        self.allowed = false;
        self.changed = false;
    }
    #[cfg(feature = "words")]
    pub fn select(&mut self, s: &Settings, path: &str) {
        self.reset();
        self.allowed = s.replace && s.dictionary_error.is_none() && listed(&s.apps, path);
        self.search = self.allowed && path == search_path().to_lowercase();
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
            if !h.is_null() && h == info.hwndFocus && info.rcCaret.bottom > info.rcCaret.top {
                let style = GetWindowLongW(h, GWL_STYLE);
                let mut class = [0; 96];
                GetClassNameW(h, class.as_mut_ptr(), 96);
                let name = decode(&class).to_ascii_lowercase();
                if name == "edit"
                    || name.starts_with("richedit")
                    || name.starts_with("windowsforms10.edit.")
                {
                    if style & (ES_PASSWORD | ES_READONLY) != 0
                        || send(
                            h,
                            windows_sys::Win32::UI::Controls::EM_GETPASSWORDCHAR,
                            0,
                            0,
                        ) != Some(0)
                    {
                        #[cfg(feature = "flags")]
                        self.field_changed();
                        return None;
                    }
                    let r = info.rcCaret;
                    let mut point = POINT {
                        x: r.left,
                        y: r.top.midpoint(r.bottom),
                    };
                    let mut bounds = RECT::default();
                    if s.mode == 2 {
                        native = Some(mouse);
                    } else if ClientToScreen(h, &mut point) != 0
                        && GetWindowRect(h, &mut bounds) != 0
                    {
                        native = checked_point([point.x as f64, point.y as f64, 0., 1.], bounds);
                    }
                }
            }
        }
        #[cfg(feature = "flags")]
        if self.native_active != native.is_some() {
            self.native_active = native.is_some();
            self.field_changed();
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
            let worker = std::thread::Builder::new()
                .name("LayoutFlag.UIA".into())
                .spawn(move || work(rx, out, g))
                .ok()?;
            self.channel = Some((tx, answer));
            self.worker = Some(worker);
        }
        let (_, rx) = self.channel.as_ref()?;
        match rx.try_recv() {
            Ok(r) => {
                self.busy = false;
                self.accept(r, generation);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.channel = None;
                self.busy = false;
                self.focus = None;
                self.gen.fetch_add(1, Ordering::Release);
                return native;
            }
            Err(mpsc::TryRecvError::Empty) => {}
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
            self.busy = self
                .channel
                .as_ref()?
                .0
                .try_send(Job {
                    #[cfg(feature = "flags")]
                    field_epoch: self.field_epoch,
                    queued: Instant::now(),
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
        self.position(mode, mouse, Instant::now())
    }
    fn position(&mut self, mode: usize, mouse: POINT, now: Instant) -> Option<POINT> {
        #[cfg(feature = "flags")]
        if self.grace.is_some_and(|end| now >= end) {
            self.focus = None;
            self.grace = None;
        }
        let r = self.focus.as_ref()?;
        if now.saturating_duration_since(r.time) > Duration::from_millis(650) {
            return None;
        }
        r.field?.position(mode, mouse, now)
    }
}

#[cfg(all(test, feature = "flags"))]
mod caret_tests {
    use super::*;
    fn sample() -> Field {
        Field {
            rect: RECT {
                left: -1900,
                top: -600,
                right: -80,
                bottom: 400,
            },
            at: Some(POINT { x: -100, y: 20 }),
            hold_until: None,
        }
    }
    #[test]
    fn web_fields_require_confirmed_writable_text() {
        for ty in [UIA_ComboBoxControlTypeId, UIA_GroupControlTypeId] {
            assert!(allows_range(ty, Some(false)));
            assert!(!allows_range(ty, None));
            assert!(!allows_range(ty, Some(true)));
        }
        assert!(!allows_range(UIA_ButtonControlTypeId, Some(false)));
        assert!(!allows_range(UIA_DocumentControlTypeId, Some(true)));
        assert!(allows_range(UIA_EditControlTypeId, None));
    }
    #[test]
    fn chat_switch_and_mouse_motion_do_not_move_field_anchor() {
        let now = Instant::now();
        let mut f = sample();
        f.at = None;
        for mouse in [POINT { x: 100, y: 200 }, POINT { x: -150, y: 0 }] {
            let p = f.position(1, mouse, now).unwrap();
            assert_eq!((p.x, p.y), (-1900, -100));
        }
        f.rect = RECT {
            left: 400,
            top: 700,
            right: 1100,
            bottom: 743,
        };
        let p = f.position(1, POINT::default(), now).unwrap();
        assert_eq!((p.x, p.y), (400, 721));
    }
    #[test]
    fn caret_wins_until_hold_expires_then_field_wins() {
        let now = Instant::now();
        let mut f = sample();
        let x = |f: Field| f.position(1, POINT::default(), now).unwrap().x;
        assert_eq!(x(f), -100);
        f.hold_until = Some(now + Duration::from_millis(1));
        assert_eq!(x(f), -100);
        f.hold_until = Some(now);
        assert_eq!(x(f), -1900);
    }
    #[test]
    fn invalid_field_hides_and_mouse_modes_still_follow_pointer() {
        let mut f = sample();
        f.at = None;
        let now = Instant::now();
        let inside = POINT { x: -200, y: 15 };
        assert_eq!(f.position(2, POINT::default(), now).unwrap().x, 0);
        assert_eq!(f.position(3, inside, now).unwrap().x, inside.x);
        assert!(f.position(3, POINT::default(), now).is_none());
        assert!(f.position(0, inside, now).is_none());
        f.rect.right = f.rect.left;
        assert!(f.position(1, inside, now).is_none());
        f.rect = RECT {
            left: i32::MIN,
            top: 0,
            right: i32::MAX,
            bottom: 42,
        };
        assert!(f.position(1, inside, now).is_none());
    }
    #[test]
    fn empty_line_and_scaled_negative_screen() {
        let p = checked_point([-140.5, -60.5, 0., 21.], sample().rect).unwrap();
        assert_eq!((p.x, p.y), (-141, -50));
        assert!(checked_point([-80., 0., 0., 16.], sample().rect).is_some());
    }
    #[test]
    fn rejects_invalid_or_off_field_geometry() {
        for coords in [
            [0., 0., 0., 0.],
            [-100., 1., 0., 0.],
            [-100., 400., 0., 10.],
            [-100., 0., -1., 10.],
            [f64::NAN, 0., 1., 10.],
            [-100., 0., 1., f64::INFINITY],
            [20., 0., 1., 10.],
        ] {
            assert!(checked_point(coords, sample().rect).is_none());
        }
    }
    #[test]
    fn selection_is_not_an_insertion_point() {
        assert!(single_insertion(Some(1), Some(0)));
        for (n, d) in [(1, -1), (1, 1), (2, 0), (0, 0)] {
            assert!(!single_insertion(Some(n), Some(d)));
        }
        assert!(!single_insertion(Some(1), None));
    }
    #[test]
    fn hold_only_same_element_and_bounds_for_120ms() {
        let start = Instant::now();
        for (same, shift, ms, expected) in [
            (true, 0, 119, true),
            (true, 0, 120, false),
            (false, 0, 10, false),
            (true, 1, 10, false),
        ] {
            let mut f = sample();
            f.at = None;
            f.rect.left += shift;
            bridge_gap(
                &mut f,
                sample(),
                start,
                start + Duration::from_millis(ms),
                same,
            );
            assert_eq!(f.at.is_some(), expected);
            if expected {
                assert_eq!(f.hold_until, Some(start + Duration::from_millis(120)));
            }
        }
    }
    #[test]
    fn owner_survives_short_gap_but_not_window_change() {
        assert!(candidate_alive(1, 1, Duration::from_millis(510)));
        assert!(!candidate_alive(1, 1, Duration::from_millis(750)));
        assert!(!candidate_alive(1, 2, Duration::ZERO));
        for ty in [
            UIA_TreeItemControlTypeId,
            UIA_MenuItemControlTypeId,
            UIA_DataItemControlTypeId,
            UIA_ListControlTypeId,
        ] {
            assert!(suggestion_candidate(ty, 1, 1));
        }
    }
    #[test]
    fn focus_gap_rechecks_without_reviving_a_closed_field() {
        let mut i = Input::default();
        let now = Instant::now();
        let row = || Reply {
            field_epoch: 0,
            generation: 0,
            field: Some(sample()),
            time: Instant::now(),
            linked: true,
            transient: false,
        };
        i.focus = Some(row());
        i.focus_event(now);
        let deadline = i.grace;
        i.accept(row(), 0);
        assert_eq!(deadline, i.grace);
        i.accept(
            Reply {
                transient: true,
                linked: false,
                field: None,
                ..row()
            },
            0,
        );
        assert!(i.last.is_none());
        assert!(i.position(1, POINT::default(), now).is_some());
        i.accept(row(), 0);
        assert!(i.focus.as_ref().unwrap().linked);
        i.field_changed();
        i.accept(row(), 0);
        assert!(i.focus.is_none());
    }
    #[test]
    fn hover_burst_keeps_verified_anchor_and_expires() {
        let mut i = Input::default();
        let now = Instant::now();
        let at = |ms| now + Duration::from_millis(ms);
        let reply = |time| Reply {
            field_epoch: 0,
            generation: 0,
            field: Some(sample()),
            time,
            linked: true,
            transient: false,
        };
        i.focus = Some(reply(now));
        for row in 0..100 {
            let t = at(row * 20);
            i.focus_event(t);
            assert!(i.position(1, POINT::default(), t).is_some());
            if row % 4 == 3 {
                i.last = Some(Instant::now());
                i.accept(
                    Reply {
                        field_epoch: i.field_epoch,
                        ..reply(t)
                    },
                    0,
                );
            }
        }
        i.focus_event(at(2000));
        i.focus_event(at(2100));
        assert!(i.position(1, POINT::default(), at(2149)).is_some());
        assert!(i.position(1, POINT::default(), at(2150)).is_none());
        i.focus = Some(reply(now));
        i.focus_event(now);
        i.last = Some(now);
        i.accept(
            Reply {
                field_epoch: i.field_epoch,
                linked: false,
                field: None,
                ..reply(now)
            },
            0,
        );
        assert!(i.position(1, POINT::default(), now).is_none());
        i.focus = Some(reply(now));
        i.reset();
        i.accept(reply(now), 1);
        assert!(i.focus.is_none());
    }
    #[test]
    #[ignore = "manual read-only UIA latency sample"]
    fn profile_focus_metadata() {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            let ui = automation().unwrap();
            let cache = focus_cache(&ui).unwrap();
            let mut times = Vec::new();
            let mut misses = 0;
            for _ in 0..100 {
                let start = Instant::now();
                if let Ok(a) = focused(&ui, Some(&cache)) {
                    let _ = a.CachedProcessId().or_else(|_| a.CurrentProcessId());
                    let _ = a
                        .CachedHasKeyboardFocus()
                        .or_else(|_| a.CurrentHasKeyboardFocus());
                    let _ = a.CachedControlType().or_else(|_| a.CurrentControlType());
                    times.push(start.elapsed().as_micros());
                } else {
                    misses += 1;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            drop(cache);
            drop(ui);
            CoUninitialize();
            times.sort_unstable();
            let n = times.len();
            assert!(n > 0);
            println!(
                "focus metadata us n={n} misses={misses} p50={} p95={} p99={}",
                times[(n - 1) / 2],
                times[(95 * n - 1) / 100],
                times[(99 * n - 1) / 100]
            );
        }
    }
    #[test]
    fn same_window_focus_event_discards_pending_reply() {
        let reply = || Reply {
            field_epoch: 1,
            transient: false,
            linked: false,
            generation: 0,
            field: Some(sample()),
            time: Instant::now(),
        };
        let mut i = Input::default();
        i.field_changed();
        i.allowed = true;
        i.last = Some(Instant::now());
        i.busy = true;
        i.accept(reply(), 0);
        assert!(i.focus.is_some());
        i.field_changed();
        assert!(i.focus.is_none());
        i.accept(reply(), 0);
        assert!(i.focus.is_none());
        assert!(i.allowed && i.busy);
        i.last = Some(Instant::now());
        i.accept(reply(), 1);
        assert!(i.focus.is_none());
        i.last = Some(Instant::now() - Duration::from_millis(501));
        i.accept(reply(), 0);
        assert!(i.focus.is_none());
    }
}
