use crate::config::*;
use std::{
    collections::HashMap,
    fs::File,
    io::BufReader,
    path::Path,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Globalization::LCIDToLocaleName,
    Graphics::Gdi::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

pub fn language(id: u16) -> String {
    let mut name = [0u16; 86];
    unsafe {
        LCIDToLocaleName(id as u32, name.as_mut_ptr(), 86, 0);
    }
    let code = decode(&name)
        .split('-')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if code.len() < 2 {
        "xx".into()
    } else {
        code
    }
}
fn png(path: &Path) -> Option<Vec<u32>> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let len = reader.output_buffer_size()?;
    if len > 16 * 1024 * 1024 {
        return None;
    }
    let mut data = vec![0; len];
    let info = reader.next_frame(&mut data).ok()?;
    let w = info.width as usize;
    let h = info.height as usize;
    match info.color_type.samples() {
        1 => reduce::<1>(&data, w, h),
        2 => reduce::<2>(&data, w, h),
        3 => reduce::<3>(&data, w, h),
        4 => reduce::<4>(&data, w, h),
        _ => None,
    }
}
fn reduce<const N: usize>(data: &[u8], w: usize, h: usize) -> Option<Vec<u32>> {
    let data = data.as_chunks::<N>().0;
    let mut out = Vec::with_capacity(384);
    for y in 0..16 {
        for x in 0..24 {
            let x0 = x * w / 24;
            let x1 = ((x + 1) * w / 24).max(x0 + 1);
            let y0 = y * h / 16;
            let y1 = ((y + 1) * h / 16).max(y0 + 1);
            let mut sum = [0u64; 3];
            for row in y0..y1 {
                for p in data.get(row * w + x0..row * w + x1)? {
                    let (r, g, b, a) = match p.as_slice() {
                        [v] => (*v, *v, *v, 255),
                        [v, a] => (*v, *v, *v, *a),
                        [r, g, b] => (*r, *g, *b, 255),
                        [r, g, b, a] => (*r, *g, *b, *a),
                        _ => return None,
                    };
                    for (s, c) in sum.iter_mut().zip([r, g, b]) {
                        *s += u64::from(255 - c) * u64::from(a);
                    }
                }
            }
            let denom = ((x1 - x0) * (y1 - y0)) as u64 * 255;
            let [r, g, b] = sum.map(|s| 255 - (s / denom) as u32);
            out.push(0xff000000 | r << 16 | g << 8 | b);
        }
    }
    Some(out)
}
fn pixels(lang: &str) -> Vec<u32> {
    (0..384)
        .map(|i| {
            let x = i % 24;
            let y = i / 24;
            match lang {
                "ru" => {
                    if y < 5 {
                        0xffffffff
                    } else if y < 11 {
                        0xff0039a6
                    } else {
                        0xffd52b1e
                    }
                }
                "en" if y < 9 && x < 11 => {
                    if y % 2 == 1 && (x + y / 2) % 3 == 1 {
                        0xffffffff
                    } else {
                        0xff26366d
                    }
                }
                "en" => {
                    if y * 13 / 16 % 2 == 0 {
                        0xffb22234
                    } else {
                        0xffffffff
                    }
                }
                _ => 0xff193067,
            }
        })
        .collect()
}
pub fn place(p: POINT, b: RECT, gap: i32, flip: bool) -> (i32, i32) {
    let x = p.x + gap + 2;
    (
        if flip && x + 24 > b.right {
            p.x - gap - 26
        } else {
            x
        },
        (p.y - 8).min(b.bottom - 16).max(b.top),
    )
}
struct Image {
    icon: HICON,
}
#[test]
fn rendered_flag() {
    unsafe {
        let img = icon(Path::new("target"), "ru");
        assert!(!img.icon.is_null());
        let dc = CreateCompatibleDC(null_mut());
        let bm = CreateBitmap(24, 16, 1, 32, null());
        let old = SelectObject(dc, bm);
        assert_ne!(
            DrawIconEx(dc, 0, 0, img.icon, 24, 16, 0, null_mut(), DI_NORMAL),
            0
        );
        let top = GetPixel(dc, 12, 2);
        let bottom = GetPixel(dc, 12, 14);
        for (x, y) in [(0, 8), (23, 8), (12, 0), (12, 15)] {
            assert_eq!(GetPixel(dc, x, y), 0x767676);
        }
        SelectObject(dc, old);
        DeleteObject(bm);
        DeleteDC(dc);
        assert_eq!(top, 0xffffff);
        assert_eq!(bottom, 0x1e2bd5);
    }
}
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.icon);
        }
    }
}
fn alpha(percent: u8) -> u8 {
    ((255 * (100 - u16::from(percent.min(90))) + 50) / 100) as u8
}
unsafe fn load_pixels(dir: &Path, lang: &str) -> Vec<u32> {
    let decoded = png(&dir.join("Flags").join(format!("{lang}.png")));
    let fallback = decoded.is_none() && !matches!(lang, "ru" | "en");
    let mut data = decoded.unwrap_or_else(|| pixels(lang));
    if fallback {
        let dc = CreateCompatibleDC(null_mut());
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = 24;
        bi.bmiHeader.biHeight = -16;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits = null_mut();
        let bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bits.is_null() {
            let old = SelectObject(dc, bm);
            let font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
            SetTextColor(dc, 0xffffff);
            SetBkMode(dc, TRANSPARENT as i32);
            let dst = bits.cast::<u32>();
            std::ptr::copy_nonoverlapping(data.as_ptr(), dst, 384);
            let mut r = RECT {
                left: 0,
                top: 0,
                right: 24,
                bottom: 16,
            };
            let mut text = wide(&lang.to_uppercase());
            DrawTextW(
                dc,
                text.as_mut_ptr(),
                -1,
                &mut r,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            GdiFlush();
            for (i, v) in data.iter_mut().enumerate() {
                *v = *dst.add(i) | 0xff000000;
            }
            SelectObject(dc, font);
            SelectObject(dc, old);
            DeleteObject(bm);
        }
        DeleteDC(dc);
    }
    // One inset pixel: keep the original dimensions and cursor offset.
    // Mid-grey remains distinct against both white and black backgrounds.
    for (y, row) in data.as_chunks_mut::<24>().0.iter_mut().enumerate() {
        if y == 0 || y == 15 {
            row.fill(0xff767676);
        } else {
            row[0] = 0xff767676;
            row[23] = 0xff767676;
        }
    }
    data
}
unsafe fn make_icon(data: &[u32]) -> Image {
    assert_eq!(data.len(), 384);
    let mask = [0u8; 64];
    let icon = CreateIcon(
        null_mut(),
        24,
        16,
        1,
        32,
        mask.as_ptr(),
        data.as_ptr().cast(),
    );
    Image { icon }
}
#[cfg(test)]
unsafe fn icon(dir: &Path, lang: &str) -> Image {
    make_icon(&load_pixels(dir, lang))
}
struct CachedFlag {
    stamp: Option<(std::time::SystemTime, u64)>,
    pixels: Vec<u32>,
    popup: Image,
    tray: Option<(u8, Image)>,
}
impl CachedFlag {
    fn stamp(dir: &Path, lang: &str) -> Option<(std::time::SystemTime, u64)> {
        let m = dir
            .join("Flags")
            .join(format!("{lang}.png"))
            .metadata()
            .ok()?;
        Some((m.modified().ok()?, m.len()))
    }
    unsafe fn tray_icon(&mut self, percent: u8) -> HICON {
        if percent == 0 {
            return self.popup.icon;
        }
        if let Some((_, img)) = self.tray.as_ref().filter(|(old, _)| *old == percent) {
            return img.icon;
        }
        // CreateIcon takes straight RGB. Scaling RGB here would dim the icon twice.
        let a = u32::from(alpha(percent));
        let mut data = [0u32; 384];
        for (out, &p) in data.iter_mut().zip(&self.pixels) {
            *out = a << 24 | (p & 0x00ff_ffff);
        }
        let img = make_icon(&data);
        let handle = img.icon;
        if handle.is_null() {
            return self.popup.icon;
        }
        self.tray = Some((percent, img));
        handle
    }
}
pub const TRAY: u32 = WM_APP + 10;
fn pulse_level(ms: u128) -> u8 {
    let distance = ms.abs_diff(500).min(500);
    (((500 - distance) * 16 + 250) / 500) as u8
}
fn pulse_pixels(original: &[u32], level: u8) -> [u32; 384] {
    let mut frame = [0; 384];
    let k = u32::from(level);
    for (i, p) in frame.iter_mut().enumerate() {
        let (x, y) = (i % 24, i / 24);
        let distance = x.min(23 - x).min(y.min(15 - y));
        let src = original[i];
        *p = if distance < 2 && k > 0 {
            let blend = |v: u32, target: u32| ((v & 255) * (16 - k) + target * k + 8) / 16;
            0xff000000 | (blend(src >> 16, 255) << 16) | (blend(src >> 8, 255) << 8) | blend(src, 0)
        } else {
            src
        };
    }
    frame
}
const SS_ICON: u32 = 3;
const SS_REALSIZEIMAGE: u32 = 2048;
pub struct Flags {
    pulse_start: Option<Instant>,
    frame: Option<(u8, Image)>,
    pub popup: HWND,
    owner: HWND,
    cache: HashMap<String, CachedFlag>,
    popup_alpha: u8,
    last: Option<(i32, i32)>,
    added: bool,
    lang: String,
}
impl Flags {
    pub unsafe fn new(owner: HWND) -> Self {
        let popup = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP | SS_ICON | SS_REALSIZEIMAGE,
            0,
            0,
            24,
            16,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        Self {
            popup_alpha: 0,
            pulse_start: None,
            frame: None,
            popup,
            owner,
            cache: HashMap::new(),
            last: None,
            added: false,
            lang: String::new(),
        }
    }
    pub unsafe fn update(
        &mut self,
        dir: &Path,
        lang: &str,
        status: &str,
        reset: bool,
        tray_transparency: u8,
    ) {
        let img = self.cache.entry(lang.to_string()).or_insert_with(|| {
            let stamp = CachedFlag::stamp(dir, lang);
            let pixels = load_pixels(dir, lang);
            CachedFlag {
                stamp,
                popup: make_icon(&pixels),
                pixels,
                tray: None,
            }
        });
        if self.lang != lang {
            self.lang = lang.into();
            SendMessageW(self.popup, STM_SETICON, img.popup.icon as usize, 0);
            self.frame = None;
        }
        let tray_icon = img.tray_icon(tray_transparency);
        let mut n = self.notify();
        n.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        n.hIcon = tray_icon;
        n.uCallbackMessage = TRAY;
        let label = wide(&format!(
            "LayoutFlag v{} • {}{status}",
            env!("LAYOUTFLAG_VERSION"),
            lang.to_uppercase()
        ));
        let mut count = (label.len() - 1).min(n.szTip.len() - 1);
        if count > 0 && (0xd800..=0xdbff).contains(&label[count - 1]) {
            count -= 1;
        }
        n.szTip[..count].copy_from_slice(&label[..count]);
        self.added = Shell_NotifyIconW(
            if self.added && !reset {
                NIM_MODIFY
            } else {
                NIM_ADD
            },
            &n,
        ) != 0;
    }
    fn notify(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.owner,
            uID: 1,
            ..Default::default()
        }
    }
    pub unsafe fn reload(&mut self, dir: &Path) {
        self.cache.retain(|lang, img| {
            if CachedFlag::stamp(dir, lang) == img.stamp {
                return true;
            }
            if self.lang == *lang {
                SendMessageW(self.popup, STM_SETICON, 0, 0);
                self.frame = None;
                self.lang.clear();
            }
            false
        });
    }
    #[cfg(feature = "gui")]
    pub unsafe fn clear(&mut self) {
        SendMessageW(self.popup, STM_SETICON, 0, 0);
        self.frame = None;
        self.pulse_start = None;
        self.lang.clear();
        self.cache.clear();
    }
    unsafe fn set_transparency(&mut self, percent: u8) {
        let value = alpha(percent);
        if self.popup_alpha != value
            && SetLayeredWindowAttributes(self.popup, 0, value, LWA_ALPHA) != 0
        {
            self.popup_alpha = value;
        }
    }
    pub fn pulse(&mut self) {
        self.pulse_start = Some(Instant::now());
    }
    pub fn pulsing(&self) -> bool {
        self.pulse_start
            .is_some_and(|t| t.elapsed().as_millis() < 1000)
    }
    pub fn cancel_pulse(&mut self) {
        self.pulse_start = None;
    }
    unsafe fn animate(&mut self) {
        if self.pulse_start.is_none() && self.frame.is_none() {
            return;
        }
        let ms = self.pulse_start.map_or(1000, |t| t.elapsed().as_millis());
        if ms >= 1000 {
            self.pulse_start = None;
        }
        let level = pulse_level(ms);
        if self.frame.as_ref().map_or(0, |f| f.0) == level {
            return;
        }
        let Some(base) = self.cache.get(&self.lang) else {
            return;
        };
        let next = (level > 0).then(|| (level, make_icon(&pulse_pixels(&base.pixels, level))));
        let handle = next.as_ref().map_or(base.popup.icon, |f| f.1.icon);
        if !handle.is_null() {
            SendMessageW(self.popup, STM_SETICON, handle as usize, 0);
            self.frame = next;
        }
    }
    pub unsafe fn display(&mut self, p: Option<POINT>, s: &Settings) {
        let Some(p) = p else {
            if self.last.take().is_some() {
                ShowWindow(self.popup, SW_HIDE);
            }
            return;
        };
        self.animate();
        self.set_transparency(s.transparency);
        let mut mon = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST), &mut mon) == 0 {
            return;
        }
        let pos = place(p, mon.rcMonitor, s.gap, s.flip);
        if self.last != Some(pos) {
            SetWindowPos(
                self.popup,
                HWND_TOPMOST,
                pos.0,
                pos.1,
                24,
                16,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            self.last = Some(pos);
        }
    }
}
#[test]
fn pulse_timing_and_border() {
    assert_eq!(
        [0, 250, 500, 750, 1000, 1100].map(pulse_level),
        [0, 8, 16, 8, 0, 0]
    );
    let original = [0xff767676; 384];
    assert_eq!(pulse_pixels(&original, 0), original);
    let peak = pulse_pixels(&original, 16);
    assert_eq!(
        peak.iter().filter(|&&p| p == 0xffffff00).count(),
        384 - 20 * 12
    );
    assert_eq!(peak[2 * 24 + 2], original[2 * 24 + 2]);
    assert_eq!(peak[25], 0xffffff00);
}
impl Drop for Flags {
    fn drop(&mut self) {
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &self.notify());
            DestroyWindow(self.popup);
        }
    }
}
#[test]
#[ignore = "manual profile comparison"]
fn profile_pulse_icon() {
    let data = pixels("ru");
    let mut times = Vec::with_capacity(3200);
    for i in 0..3232 {
        let start = Instant::now();
        let image = unsafe { make_icon(&pulse_pixels(&data, (i % 16 + 1) as u8)) };
        assert!(!image.icon.is_null());
        drop(image);
        if i >= 32 {
            times.push(start.elapsed().as_nanos());
        }
    }
    times.sort_unstable();
    println!(
        "pulse frame incl CreateIcon/DestroyIcon ns median={} p95={} max={}",
        times[1599], times[3039], times[3199]
    );
}
#[test]
#[ignore = "manual profile comparison"]
fn profile_media_png() {
    let path = std::path::PathBuf::from(format!("target/sample-{}.png", std::process::id()));
    let mut encoder = png::Encoder::new(File::create_new(&path).unwrap(), 1536, 1024);
    encoder.set_color(png::ColorType::Rgba);
    let data: Vec<u8> = (0..1536 * 1024 * 4).map(|i| (i % 251) as u8).collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&data)
        .unwrap();
    let mut times = Vec::new();
    for i in 0..=200 {
        let start = std::time::Instant::now();
        std::hint::black_box(png(&path).unwrap());
        if i > 0 {
            times.push(start.elapsed().as_micros());
        }
    }
    std::fs::remove_file(path).unwrap();
    times.sort_unstable();
    println!("PNG us median={} p95={}", times[99], times[189]);
}
#[test]
fn stripes_and_reload() {
    let dir = std::path::PathBuf::from(format!("target/stripe-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Flags")).unwrap();
    let file = dir.join("Flags/de.png");
    let mut enc = png::Encoder::new(File::create(&file).unwrap(), 48, 16);
    enc.set_color(png::ColorType::Grayscale);
    enc.write_header()
        .unwrap()
        .write_image_data(&[0, 255].repeat(384))
        .unwrap();
    let px = png(&file).unwrap();
    assert_eq!(px, vec![0xff808080; 384]);
    unsafe {
        let mut f = Flags::new(null_mut());
        f.cache.insert(
            "de".into(),
            CachedFlag {
                stamp: CachedFlag::stamp(&dir, "de"),
                popup: make_icon(&px),
                pixels: px,
                tray: None,
            },
        );
        f.reload(&dir);
        assert_eq!(f.cache.len(), 1);
        std::fs::remove_file(file).unwrap();
        f.reload(&dir);
        assert!(f.cache.is_empty());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn custom_and_invalid_png() {
    let dir = std::path::PathBuf::from(format!("target/flags-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Flags")).unwrap();
    let path = dir.join("Flags/de.png");
    assert_eq!(language(0x407), "de");
    let mut enc = png::Encoder::new(File::create_new(&path).unwrap(), 1, 1);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header()
        .unwrap()
        .write_image_data(&[12, 34, 56, 255])
        .unwrap();
    assert_eq!(png(&path).unwrap(), vec![0xff0c2238; 384]);
    let framed = unsafe { load_pixels(&dir, "de") };
    assert_eq!(framed.iter().filter(|&&p| p == 0xff767676).count(), 76);
    assert_eq!(framed.iter().filter(|&&p| p == 0xff0c2238).count(), 22 * 14);
    std::fs::write(&path, b"broken").unwrap();
    assert!(png(&path).is_none());
    unsafe {
        assert!(!icon(&dir, "de").icon.is_null());
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn independent_alpha() {
    unsafe {
        let mut flags = Flags::new(null_mut());
        let pixels = load_pixels(Path::new("target"), "ru");
        let mut img = CachedFlag {
            stamp: None,
            popup: make_icon(&pixels),
            pixels,
            tray: None,
        };
        let dc = CreateCompatibleDC(null_mut());
        let bm = CreateBitmap(24, 16, 1, 32, null());
        let old = SelectObject(dc, bm);
        for (percent, expected) in [(0, 255u8), (50, 128), (90, 26), (0, 255)] {
            flags.set_transparency(percent);
            let mut actual = 0;
            assert_ne!(
                GetLayeredWindowAttributes(flags.popup, null_mut(), &mut actual, null_mut()),
                0
            );
            assert_eq!(actual, expected);
            let handle = img.tray_icon(percent);
            assert_eq!(handle, img.tray_icon(percent));
            assert_ne!(PatBlt(dc, 0, 0, 24, 16, BLACKNESS), 0);
            assert_ne!(
                DrawIconEx(dc, 0, 0, handle, 24, 16, 0, null_mut(), DI_NORMAL),
                0
            );
            assert_eq!(GetPixel(dc, 12, 2), u32::from(expected) * 0x10101);
            let edge = GetPixel(dc, 0, 8) & 255;
            assert!(edge.abs_diff(118 * u32::from(expected) / 255) <= 1);
            assert_eq!(img.tray_icon(0), img.popup.icon);
        }
        SelectObject(dc, old);
        DeleteObject(bm);
        DeleteDC(dc);
    }
}
#[test]
fn edges() {
    let b = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1080,
    };
    assert_eq!(place(POINT { x: -1, y: 0 }, b, 12, true), (-39, 0));
    assert_eq!(place(POINT { x: -100, y: 1079 }, b, 12, true), (-86, 1064));
    assert_eq!(language(0x419), "ru");
    assert_eq!(language(0x409), "en");
}
