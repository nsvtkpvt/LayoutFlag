use super::*;
use std::{fs, process::Command};
use windows_sys::Win32::UI::{Controls::Dialogs::*, Shell::ShellExecuteW};

unsafe extern "system" fn dialog(_: HWND, msg: u32, w: usize, l: isize) -> isize {
    match msg {
        WM_INITDIALOG => return 1,
        WM_CLOSE => post(CONTROL, 2, 0),
        WM_HSCROLL if l != 0 => post(
            PREVIEW,
            GetDlgCtrlID(l as HWND) as usize,
            (w & 65535) as isize,
        ),
        WM_COMMAND => {
            let id = w & 65535;
            let cmd = w >> 16;
            if cmd == 0 || (cmd == 1 && matches!(id, 10 | 809 | 819)) {
                post(CONTROL, id, cmd as isize);
            }
        }
        WM_NOTIFY if l != 0 => {
            let header = &*(l as *const NMHDR);
            if header.idFrom == 402 && header.code == LVN_ITEMCHANGED {
                post(ROW, 0, 0);
            }
            return 0;
        }
        _ => return 0,
    }
    1
}
unsafe fn send(h: HWND, id: i32, m: u32, w: usize, l: isize) -> isize {
    SendDlgItemMessageW(h, id, m, w, l)
}
unsafe fn label(h: HWND, id: i32, value: &str) {
    SetDlgItemTextW(h, id, wide(value).as_ptr());
}
unsafe fn text(h: HWND, id: i32) -> String {
    let len = GetWindowTextLengthW(GetDlgItem(h, id)) + 1;
    let mut v = vec![0; len as usize];
    GetDlgItemTextW(h, id, v.as_mut_ptr(), len);
    decode(&v).trim().to_string()
}
unsafe fn confirm(h: HWND, question: &str) -> bool {
    MessageBoxW(
        h,
        wide(question).as_ptr(),
        wide("LayoutFlag").as_ptr(),
        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
    ) == IDYES
}
unsafe fn list(h: HWND, id: i32, paths: &[String]) {
    send(h, id, LB_RESETCONTENT, 0, 0);
    let mut longest = 0;
    for path in paths {
        let name = std::path::Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let line = format!("{name}   —   {path}");
        send(h, id, LB_ADDSTRING, 0, wide(&line).as_ptr() as isize);
        longest = longest.max(line.chars().count());
    }
    send(h, id, LB_SETHORIZONTALEXTENT, longest * 13, 0);
}
unsafe fn file(h: HWND) -> Option<String> {
    let mut buffer = [0; 4096];
    let filter = wide("Программы (*.exe)\0*.exe\0");
    let mut picker = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: h,
        lpstrFilter: filter.as_ptr(),
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: 4096,
        Flags: OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    (GetOpenFileNameW(&mut picker) != 0).then(|| decode(&buffer))
}
unsafe fn open_path(h: HWND, path: &str) -> io::Result<()> {
    if ShellExecuteW(
        h,
        wide("open").as_ptr(),
        wide(path).as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as usize
        <= 32
    {
        return Err(error("Не удалось открыть: ".to_string() + path));
    }
    Ok(())
}
fn boot() -> String {
    format!("\"{}\"", std::env::current_exe().unwrap().display())
}
unsafe fn registry(h: HWND, path: &str) -> io::Result<()> {
    let key = format!("HKEY_CURRENT_USER\\{path}");
    if !FindWindowW(wide("RegEdit_RegEdit").as_ptr(), null()).is_null() {
        message(h, &format!("В уже открытом редакторе перейдите к {key}"));
        return Ok(());
    }
    reg_set(
        r"Software\Microsoft\Windows\CurrentVersion\Applets\Regedit",
        "LastKey",
        Some(&key),
    )?;
    open_path(h, &system().join("regedit.exe").to_string_lossy())
}
unsafe fn delay(h: HWND) {
    let flags = reg_get(RESPONSE, "Flags").and_then(|v| v.parse::<u32>().ok());
    let val = reg_get(RESPONSE, DELAY);
    let active = match flags {
        Some(v) if v & 1 != 0 => "включена",
        Some(_) => "выключена",
        None => "нет данных",
    };
    label(
        h,
        703,
        &format!(
            "Фильтрация: {active}. Значение в реестре: {} мс",
            val.as_deref().unwrap_or("—")
        ),
    );
    label(h, 704, val.as_deref().unwrap_or_default());
}
unsafe fn page(h: HWND, index: i32) {
    let mut item = GetWindow(h, GW_CHILD);
    while !item.is_null() {
        let id = GetDlgCtrlID(item);
        if id >= 100 {
            ShowWindow(
                item,
                if id / 100 == index + 1 {
                    SW_SHOWNA
                } else {
                    SW_HIDE
                },
            );
        }
        item = GetWindow(item, GW_HWNDNEXT);
    }
}
#[test]
fn hidden_reload() {
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        });
        let dir = PathBuf::from(format!("target/panel-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let ini = dir.join("LayoutFlag.ini");
        let words = dir.join("Words.json");
        let mut app = make_app(dir.clone(), Settings::start(&dir).unwrap(), null_mut());
        let h = CreateDialogParamW(
            GetModuleHandleW(null()),
            100usize as *const u16,
            null_mut(),
            Some(dialog),
            0,
        );
        assert!(!h.is_null());
        app.panel = h;
        app.dirty = true;
        fs::write(&ini, "Mode=1\nMode=2").unwrap();
        assert!(app.read_panel(false).is_err());
        assert!(app.dirty);
        fs::write(
            &ini,
            "Replace=True\nOpacity=55\nAutoTone=@system\nAutoVolume=31",
        )
        .unwrap();
        fs::remove_file(&words).unwrap();
        app.read_panel(false).unwrap();
        assert!(!app.dirty);
        assert_eq!(send(h, 117, WM_USER, 0, 0), 55);
        assert_eq!(send(h, 822, WM_USER, 0, 0), 31);
        assert_eq!(send(h, 819, CB_GETCURSEL, 0, 0), 0);
        assert_ne!(IsWindowEnabled(GetDlgItem(h, 412)), 0);
        for data in [b"{".as_slice(), &[255]] {
            fs::write(&words, data).unwrap();
            app.read_panel(false).unwrap();
            assert_ne!(IsWindowEnabled(GetDlgItem(h, 301)), 0);
            assert_eq!(IsDlgButtonChecked(h, 301), BST_CHECKED);
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 412)), 0);
            assert_eq!(IsWindowEnabled(GetDlgItem(h, 407)), 0);
            assert!(app.read_panel(true).is_err());
            assert_eq!(fs::read(&words).unwrap(), data);
        }
        fs::remove_file(&words).unwrap();
        fs::write(&ini, "[Words]\nx=1\nx=2").unwrap();
        app.read_panel(false).unwrap();
        assert_eq!(IsWindowEnabled(GetDlgItem(h, 412)), 0);
        fs::write(&ini, "Replace=False").unwrap();
        assert!(app.read_panel(true).is_err());
        app.read_panel(false).unwrap();
        app.read_panel(true).unwrap();
        assert!(words.exists());
        drop(app);
        fs::remove_dir_all(dir).unwrap();
    }
}
#[test]
fn hidden_controls() {
    const TBM_GETPOS: u32 = WM_USER;
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        });
        let h = CreateDialogParamW(
            GetModuleHandleW(null()),
            100usize as *const u16,
            null_mut(),
            Some(dialog),
            0,
        );
        assert!(!h.is_null());
        for id in [117, 412, 808, 809, 810, 812, 819, 820, 822] {
            assert!(!GetDlgItem(h, id).is_null(), "{id}");
        }
        send(h, 117, TBM_SETRANGEMIN, 1, 15);
        send(h, 117, TBM_SETRANGEMAX, 1, 100);
        for (n, result) in [(0, 15), (15, 15), (50, 50), (101, 100)] {
            send(h, 117, TBM_SETPOS, 1, n);
            assert_eq!(send(h, 117, TBM_GETPOS, 0, 0), result);
        }
        for (id, pos) in [(812, 20), (822, 80)] {
            send(h, id, TBM_SETPOS, 1, pos);
        }
        assert_eq!(send(h, 812, TBM_GETPOS, 0, 0), 20);
        assert_eq!(send(h, 822, TBM_GETPOS, 0, 0), 80);
        DestroyWindow(h);
    }
}
impl App {
    unsafe fn sounds(&mut self) {
        let h = self.panel;
        self.tones = vec![String::new(), "@system".into()];
        if let Ok(entries) = fs::read_dir(self.dir.join("Sounds")) {
            for file in entries.flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                if name.to_lowercase().ends_with(".wav") && file.path().is_file() {
                    self.tones.push(name);
                }
            }
        }
        self.tones[2..].sort();
        if !self.tones.contains(&self.s.tone) {
            self.tones.push(self.s.tone.clone());
        }
        if !self.tones.contains(&self.s.auto_tone) {
            self.tones.push(self.s.auto_tone.clone());
        }
        send(h, 809, CB_RESETCONTENT, 0, 0);
        send(h, 819, CB_RESETCONTENT, 0, 0);
        for (i, key) in self.tones.iter().enumerate() {
            let name = match i {
                0 => "Мягкий сигнал",
                1 => "Системный сигнал",
                _ => key,
            };
            send(h, 809, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
            if *key == self.s.tone {
                send(h, 809, CB_SETCURSEL, i, 0);
            }
            if i != 1 {
                let name = if i == 0 {
                    "Двойной сигнал"
                } else {
                    key
                };
                let index = send(h, 819, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
                if *key == self.s.auto_tone {
                    send(h, 819, CB_SETCURSEL, index as usize, 0);
                }
            }
        }
    }
    unsafe fn grid(&mut self) {
        let h = self.panel;
        send(h, 402, WM_SETREDRAW, 0, 0);
        send(h, 402, LVM_DELETEALLITEMS, 0, 0);
        for (i, (k, v)) in self.s.words.iter().enumerate() {
            let num = (i + 1).to_string();
            for (col, value) in [num.as_str(), k, v.as_str().unwrap_or_default()]
                .iter()
                .enumerate()
            {
                let mut txt = wide(value);
                let row = LVITEMW {
                    mask: LVIF_TEXT,
                    iItem: i as i32,
                    iSubItem: col as i32,
                    pszText: txt.as_mut_ptr(),
                    ..Default::default()
                };
                send(
                    h,
                    402,
                    if col == 0 {
                        LVM_INSERTITEMW
                    } else {
                        LVM_SETITEMTEXTW
                    },
                    i,
                    &row as *const _ as isize,
                );
            }
        }
        send(h, 402, WM_SETREDRAW, 1, 0);
        windows_sys::Win32::Graphics::Gdi::InvalidateRect(GetDlgItem(h, 402), null(), 1);
        label(h, 401, &format!("Всего слов: {}", self.s.words.len()));
        let ready = self.s.dictionary_error.is_none();
        let missing = !ready && self.s.can_init_words(&self.dir);
        if !ready {
            label(
                h,
                401,
                if missing {
                    "Словарь не найден"
                } else {
                    "Ошибка словаря"
                },
            );
        }
        label(
            h,
            301,
            if ready {
                "Автозамена в разрешённых программах"
            } else {
                "Автозамена (приостановлена: проверьте словарь)"
            },
        );
        for id in [407, 408, 409, 412] {
            EnableWindow(
                GetDlgItem(h, id),
                i32::from(match id {
                    412 => missing,
                    408 | 409 => false,
                    _ => ready,
                }),
            );
        }
        CheckDlgButton(h, 301, u32::from(self.s.replace));
        self.selected = None;
        label(h, 405, "");
        label(h, 406, "");
    }
    pub unsafe fn load_row(&mut self) {
        if self.panel.is_null() {
            return;
        }
        let index = send(
            self.panel,
            402,
            LVM_GETNEXTITEM,
            usize::MAX,
            LVNI_SELECTED as isize,
        );
        self.selected = usize::try_from(index).ok();
        for id in [408, 409] {
            EnableWindow(
                GetDlgItem(self.panel, id),
                i32::from(self.selected.is_some()),
            );
        }
        if let Some((k, v)) = self.selected.and_then(|i| self.s.words.iter().nth(i)) {
            label(self.panel, 405, k);
            label(self.panel, 406, v.as_str().unwrap_or_default());
        }
    }
    pub unsafe fn open(&mut self) -> io::Result<()> {
        if !self.panel.is_null() {
            ShowWindow(self.panel, SW_RESTORE);
            SetForegroundWindow(self.panel);
            return Ok(());
        }
        let instance = GetModuleHandleW(null());
        let h = CreateDialogParamW(
            instance,
            100usize as *const u16,
            null_mut(),
            Some(dialog),
            0,
        );
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.panel = h;
        // Win32 resource ordinal (MAKEINTRESOURCEW), not a string address.
        let icon = LoadIconW(instance, std::ptr::without_provenance(1));
        SendMessageW(h, WM_SETICON, ICON_BIG as usize, icon as isize);
        SendMessageW(h, WM_SETICON, ICON_SMALL as usize, icon as isize);
        for title in [
            "Флаг",
            "Ввод",
            "Автозамена",
            "Словарь",
            "Игры",
            "Windows",
            "Задержка",
            "Звуки",
        ] {
            send(h, 10, LB_ADDSTRING, 0, wide(title).as_ptr() as isize);
        }
        send(h, 10, LB_SETCURSEL, 0, 0);
        page(h, 0);
        self.sync_controls();
        let mut r = RECT::default();
        GetClientRect(GetDlgItem(h, 402), &mut r);
        let usable = (r.right - 35).max(160);
        send(
            h,
            402,
            LVM_SETEXTENDEDLISTVIEWSTYLE,
            0,
            (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize,
        );
        for (i, key) in ["№", "Исходное слово", "Замена"].iter().enumerate() {
            let mut title = wide(key);
            let col = LVCOLUMNW {
                mask: LVCF_WIDTH | LVCF_TEXT,
                cx: if i == 0 { usable / 7 } else { usable * 3 / 7 },
                pszText: title.as_mut_ptr(),
                ..Default::default()
            };
            send(h, 402, LVM_INSERTCOLUMNW, i, &col as *const _ as isize);
        }
        self.grid();
        ShowWindow(h, SW_SHOW);
        SetForegroundWindow(h);
        Ok(())
    }
    unsafe fn sync_controls(&mut self) {
        let h = self.panel;
        for (id, val) in [
            (101, self.s.flip),
            (808, self.s.sound),
            (301, self.s.replace),
            (501, self.s.game),
            (601, reg_get(RUN, "LayoutFlag").as_deref() == Some(&boot())),
        ] {
            CheckDlgButton(h, id, val as u32);
        }
        CheckRadioButton(h, 201, 204, 201 + self.s.mode as i32);
        send(h, 117, TBM_SETRANGEMIN, 1, 15);
        for (id, max, v) in [
            (103, 120, self.s.gap),
            (812, 100, self.s.volume as i32),
            (822, 100, self.s.auto_volume as i32),
            (117, 100, self.s.opacity as i32),
        ] {
            send(h, id, TBM_SETRANGEMAX, 1, max);
            send(h, id, TBM_SETPOS, 1, v as isize);
        }
        label(h, 102, &format!("Отступ: {} пикс.", self.s.gap));
        label(h, 811, &format!("Громкость: {} %", self.s.volume));
        label(h, 821, &format!("Громкость: {} %", self.s.auto_volume));
        label(h, 116, &format!("Непрозрачность: {} %", self.s.opacity));
        label(h, 104, "Наведите мышь для проверки флага");
        label(h, 206, "Щёлкните для проверки ввода");
        self.sounds();
        list(h, 303, &self.s.apps);
        list(h, 503, &self.s.games);
        delay(h);
    }
    unsafe fn read_panel(&mut self, create: bool) -> io::Result<()> {
        let loaded = {
            let _guard = crate::storage::lock(&self.dir)?;
            if create {
                self.s.check_snapshot(&self.dir)?;
            }
            let mut loaded = Settings::load(&self.dir)?;
            if create {
                loaded.init_words(&self.dir)?;
            }
            loaded
        };
        self.input.reset();
        if !self.h.is_null() {
            KillTimer(self.h, 2);
        }
        self.dirty = false;
        self.s = loaded;
        self.player = Default::default();
        self.flags.opacity(self.s.opacity);
        self.sync_controls();
        self.grid();
        Ok(())
    }
    pub unsafe fn slider(&mut self, id: i32) {
        let h = self.panel;
        if h.is_null() {
            return;
        }
        let pos = send(h, id, WM_USER, 0, 0) as i32; // TBM_GETPOS
        match id {
            103 => {
                self.s.gap = pos.clamp(0, 120);
                label(h, 102, &format!("Отступ: {pos} пикс."));
                self.preview = Some(Instant::now());
                self.tick();
            }
            117 => {
                self.s.opacity = pos.clamp(15, 100) as u8;
                self.flags.opacity(self.s.opacity);
                label(h, 116, &format!("Непрозрачность: {} %", self.s.opacity));
                self.preview = Some(Instant::now());
                self.tick();
            }
            812 | 822 => {
                let vol = pos.clamp(0, 100) as u8;
                if id == 812 {
                    self.s.volume = vol
                } else {
                    self.s.auto_volume = vol
                }
                label(h, id - 1, &format!("Громкость: {vol} %"));
            }
            _ => return,
        }
        self.save();
    }
    unsafe fn edit(&mut self, id: i32) -> io::Result<()> {
        let h = self.panel;
        let k = text(h, 405);
        let v = text(h, 406);
        let mut words = (*self.s.words).clone();
        if id == 407 {
            if words.contains_key(&k) {
                return Err(error(
                    "Слово уже есть. Для правки выберите строку и нажмите «Изменить».",
                ));
            }
            words.insert(k, v.into());
        } else {
            let Some(i) = self.selected else {
                return Err(error("Сначала выберите строку в таблице"));
            };
            let Some((old, _)) = words.iter().nth(i) else {
                return Ok(());
            };
            let old = old.clone();
            if id == 409 {
                if !confirm(h, &format!("Удалить слово «{old}»?")) {
                    return Ok(());
                }
                words.shift_remove(&old);
            } else {
                if old != k && words.contains_key(&k) {
                    return Err(error("Это слово уже есть в словаре"));
                }
                words = words
                    .into_iter()
                    .map(|(key, value)| {
                        if key == old {
                            (k.clone(), v.clone().into())
                        } else {
                            (key, value)
                        }
                    })
                    .collect();
            }
        }
        let mut next = self.s.clone();
        next.set_words(words)?;
        {
            let _guard = crate::storage::lock(&self.dir)?;
            next.check_snapshot(&self.dir)?;
            next.save_words(&self.dir)?;
        }
        self.s = next;
        self.grid();
        self.select(GetForegroundWindow());
        Ok(())
    }
    pub unsafe fn command(&mut self, id: i32, _code: i32) -> io::Result<()> {
        let h = self.panel;
        if h.is_null() {
            return Ok(());
        }
        let checked = || IsDlgButtonChecked(h, id) == BST_CHECKED;
        match id {
            2 => {
                self.flush();
                self.panel = null_mut();
                DestroyWindow(h);
                return Ok(());
            }
            10 => {
                let n = send(h, 10, LB_GETCURSEL, 0, 0) as i32;
                page(h, n);
                if n == 6 {
                    delay(h);
                }
                return Ok(());
            }
            101 => self.s.flip = checked(),
            105 | 813 | 410 => {
                return open_path(
                    h,
                    &self
                        .dir
                        .join(match id {
                            105 => "Flags",
                            813 => "Sounds",
                            _ => "",
                        })
                        .to_string_lossy(),
                )
            }
            106 => {
                self.flags.clear();
                self.tray(false);
                return Ok(());
            }
            808 => {
                self.s.sound = checked();
                if !self.s.sound {
                    self.player.stop();
                }
            }
            809 | 819 => {
                let Ok(mut i) = usize::try_from(send(h, id, CB_GETCURSEL, 0, 0)) else {
                    return Ok(());
                };
                if id == 819 && i > 0 {
                    i += 1;
                }
                if let Some(name) = self.tones.get(i) {
                    if id == 819 {
                        self.s.auto_tone = name.clone()
                    } else {
                        self.s.tone = name.clone()
                    }
                }
            }
            810 | 820 => return self.player.play(&self.dir, &self.s, true, id == 820),
            814 => {
                self.sounds();
                return Ok(());
            }
            201..=204 => self.s.mode = (id - 201) as usize,
            301 => {
                if checked() && self.s.dictionary_error.is_some() {
                    CheckDlgButton(h, 301, u32::from(self.s.replace));
                    return self.s.require_words();
                }
                self.s.replace = checked();
            }
            501 => self.s.game = checked(),
            304..=306 | 504 | 505 => {
                let (paths, lb) = if id >= 500 {
                    (&mut self.s.games, 503)
                } else {
                    (&mut self.s.apps, 303)
                };
                if id == 306 || id == 505 {
                    let n = send(h, lb, LB_GETCURSEL, 0, 0) as usize;
                    if n < paths.len() {
                        paths.remove(n);
                    }
                } else if let Some(path) = if id == 305 {
                    Some(search_path())
                } else {
                    file(h)
                } {
                    if !input::listed(paths, &path.to_lowercase()) {
                        paths.push(path);
                    }
                }
                list(h, lb, paths);
            }
            407..=409 => return self.edit(id),
            411 | 412 => {
                if id == 412 && !confirm(h, "Создать Words.json со стандартными словами?")
                {
                    return Ok(());
                }
                if id==412 {
                    self.flush();
                    if self.dirty{return Ok(());}
                }else if self.dirty && !confirm(h,"Отменить несохранённые изменения и перечитать настройки и словарь с диска?"){
                    return Ok(());
                }
                self.read_panel(id == 412)?;
                self.select(GetForegroundWindow());
                self.tray(false);
                self.tick();
                return self.s.require_words();
            }
            601 => {
                let value = boot();
                let old = reg_get(RUN, "LayoutFlag");
                let result = if checked() {
                    if let Some(other) = startup_conflict("LayoutFlag") {
                        CheckDlgButton(h, 601, 0);
                        return Err(error(format!("Сначала отключите автозапуск {other}")));
                    }
                    if old.is_some()
                        && old.as_ref() != Some(&value)
                        && !confirm(h, "Заменить существующую запись автозапуска LayoutFlag?")
                    {
                        CheckDlgButton(h, 601, 0);
                        return Ok(());
                    }
                    reg_set(RUN, "LayoutFlag", Some(&value))
                } else if old.as_ref() == Some(&value) {
                    reg_set(RUN, "LayoutFlag", None)
                } else {
                    Ok(())
                };
                CheckDlgButton(
                    h,
                    601,
                    (reg_get(RUN, "LayoutFlag").as_ref() == Some(&value)) as u32,
                );
                return result;
            }
            603 => {
                Command::new(system().join(r"System32\rundll32.exe"))
                    .args([
                        "Shell32.dll,Control_RunDLL",
                        "input.dll,,",
                        "{C07337D3-DB2C-4D0B-9A93-B722A6C106E2}",
                        "{HOTKEYS}",
                    ])
                    .spawn()?;
                return Ok(());
            }
            604 => return open_path(h, "ms-settings:typing-advanced"),
            606 => return registry(h, TOGGLE),
            707 => return registry(h, RESPONSE),
            706 => {
                let before = reg_get(RESPONSE, DELAY)
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or_else(|| error("Параметр недоступен"))?;
                let after = text(h, 704)
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n <= 2000)
                    .ok_or_else(|| error("Введите значение от 0 до 2000 мс"))?;
                if before!=after&&confirm(h,&format!("Изменить DelayBeforeAcceptance с {before} на {after} мс для всех клавиш? Фильтрация не включится автоматически.")){
                    reg_set(RESPONSE,DELAY,Some(&after.to_string()))?;if reg_get(RESPONSE,DELAY)!=Some(after.to_string()){return Err(error("Не удалось подтвердить запись"))}
                }
                delay(h);
                return Ok(());
            }
            _ => return Ok(()),
        }
        self.select(GetForegroundWindow());
        self.tick();
        self.save();
        self.flush();
        Ok(())
    }
}
