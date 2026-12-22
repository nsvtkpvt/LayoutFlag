use super::*;
use std::{env, fs, process::Command, thread, time::Duration};
#[cfg(not(test))]
const NAME: &str = env!("EDITION");
#[cfg(test)]
const NAME: &str = "LayoutFlag.Test.Hidden.v12";
#[cfg(feature = "flags")]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum TrayAction {
    Command(&'static [&'static str]),
    Edit(&'static str),
    Console,
    Folder,
    Exit,
}

#[cfg(feature = "flags")]
pub(super) fn tray_items(enabled: bool) -> Vec<(&'static str, TrayAction)> {
    let startup = env::current_exe()
        .ok()
        .is_some_and(|p| reg_get(RUN, NAME) == Some(format!("\"{}\" start", p.display())));
    vec![
        if enabled {
            ("Приостановить", TrayAction::Command(&["enable", "off"]))
        } else {
            ("Возобновить", TrayAction::Command(&["enable", "on"]))
        },
        (
            "Открыть настройки (INI)",
            TrayAction::Edit("LayoutFlag.ini"),
        ),
        #[cfg(feature = "words")]
        ("Открыть словарь (JSON)", TrayAction::Edit("Words.json")),
        (
            "Применить изменения из файлов",
            TrayAction::Command(&["reload"]),
        ),
        ("Открыть консоль управления", TrayAction::Console),
        if startup {
            (
                "Отключить автозапуск",
                TrayAction::Command(&["startup", "off"]),
            )
        } else {
            (
                "Включить автозапуск",
                TrayAction::Command(&["startup", "on"]),
            )
        },
        ("Открыть папку программы", TrayAction::Folder),
        ("Выход", TrayAction::Exit),
    ]
}
#[cfg(feature = "flags")]
pub(super) fn tray_action(action: TrayAction, dir: &std::path::Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    match action {
        TrayAction::Exit => unsafe { post(EXIT, 0, 0) },
        TrayAction::Edit(name) => {
            let file = dir.join(name);
            if !file.is_file() {
                return Err(error(format!("Файл {name} не найден")));
            }
            Command::new(system().join("System32/notepad.exe"))
                .arg(file)
                .spawn()?;
        }
        TrayAction::Folder => {
            Command::new(system().join("explorer.exe"))
                .arg(dir)
                .spawn()?;
        }
        TrayAction::Console => {
            let handle = open_console(dir, false)?;
            unsafe {
                CloseHandle(handle);
            }
        }
        TrayAction::Command(args) => {
            // reload waits for our message loop, so never wait on the UI thread.
            let exe = env::current_exe()?;
            thread::Builder::new().spawn(move || {
                let result = Command::new(exe)
                    .args(args)
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
                let reason = match result {
                    Ok(out) if out.status.success() => return,
                    Ok(out) => String::from_utf8_lossy(&out.stderr).into_owned(),
                    Err(e) => e.to_string(),
                };
                unsafe { message(null_mut(), &reason) }
            })?;
        }
    }
    Ok(())
}
#[cfg(feature = "flags")]
fn console_environment(exe: &std::path::Path) -> io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let name = exe.file_name().ok_or_else(|| error("Нет имени EXE"))?;
    // Keep the filename out of cmd's command line: even %PATH% can be a
    // literal part of a filename. Only the child sees the added variable.
    let mut vars: Vec<_> = env::vars_os()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("LAYOUTFLAG_EXE"))
        .collect();
    vars.push(("LAYOUTFLAG_EXE".into(), name.to_owned()));
    vars.sort_by_cached_key(|(k, _)| k.to_string_lossy().to_uppercase());
    let mut block = Vec::new();
    for (key, value) in vars {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    Ok(block)
}
#[cfg(feature = "flags")]
fn open_console(dir: &std::path::Path, hidden: bool) -> io::Result<HANDLE> {
    use std::os::windows::ffi::OsStrExt;
    let cmd = system().join("System32/cmd.exe");
    let encode = |p: &std::path::Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // A background instance has no console. Let Windows create all three
    // standard handles instead of passing the resident's streams to cmd.
    let environment = console_environment(&env::current_exe()?)?;
    let mut line = wide(concat!(
        "cmd.exe /d /v:off /k title ",
        env!("EDITION"),
        r#" & echo ".\%LAYOUTFLAG_EXE%" help"#
    ));
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: if hidden { STARTF_USESHOWWINDOW } else { 0 },
        wShowWindow: SW_HIDE as u16,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    unsafe {
        if CreateProcessW(
            encode(&cmd).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            encode(dir).as_ptr(),
            &startup,
            &mut info,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(info.hThread);
        Ok(info.hProcess)
    }
}
#[cfg(all(test, feature = "flags"))]
#[test]
fn console_stays_open() {
    let dir = env::current_dir()
        .unwrap()
        .join(format!("target/console test {}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let h = open_console(&dir, true).unwrap();
    unsafe {
        let result = WaitForSingleObject(h, 750);
        if result == WAIT_TIMEOUT {
            TerminateProcess(h, 0);
            WaitForSingleObject(h, 2000);
        }
        CloseHandle(h);
        fs::remove_dir(&dir).unwrap();
        assert_eq!(result, WAIT_TIMEOUT);
    }
}
#[cfg(all(test, feature = "flags"))]
#[test]
fn tray_choices() {
    for enabled in [false, true] {
        let items = tray_items(enabled);
        assert_eq!(items.len(), if cfg!(feature = "words") { 8 } else { 7 });
        let expected = if enabled {
            TrayAction::Command(&["enable", "off"])
        } else {
            TrayAction::Command(&["enable", "on"])
        };
        assert_eq!(items[0].1, expected);
        assert_eq!(items.last().unwrap().1, TrayAction::Exit);
        assert_eq!(
            items.iter().any(|i| i.1 == TrayAction::Edit("Words.json")),
            cfg!(feature = "words")
        );
    }
}
fn window() -> HWND {
    unsafe { FindWindowW(wide(NAME).as_ptr(), wide("LayoutFlag").as_ptr()) }
}
fn owned() -> io::Result<HWND> {
    let h = window();
    if !h.is_null() && !same_executable(h)? {
        return Err(error("Запущена другая копия LayoutFlag"));
    }
    Ok(h)
}
fn query(h: HWND, msg: u32) -> io::Result<usize> {
    let mut result = 0;
    if unsafe {
        SendMessageTimeoutW(
            h,
            msg,
            0,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            100,
            &mut result,
        )
    } == 0
    {
        return Err(error("Нет ответа экземпляра"));
    }
    Ok(result)
}
fn status_snapshot(mut read: impl FnMut(u32) -> io::Result<usize>) -> io::Result<(usize, usize)> {
    for _ in 0..4 {
        let revision = read(QUERY_REV)?;
        let code = read(QUERY_ERR)?;
        if read(QUERY_REV)? == revision {
            return Ok((revision, code));
        }
    }
    Err(error(
        "Состояние изменилось во время проверки. Повторите status",
    ))
}
fn reload(s: &Settings, required: bool) -> io::Result<()> {
    let h = owned()?;
    if h.is_null() && !required {
        return Ok(());
    }
    if h.is_null() {
        return Err(error("Не запущено"));
    }
    let before = query(h, QUERY_REV)?;
    if before == 0 {
        return Err(error("Экземпляр не готов или устарел"));
    }
    if unsafe { PostMessageW(h, RELOAD, 0, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        thread::sleep(Duration::from_millis(10));
        let rev = query(h, QUERY_REV)?;
        if rev == before {
            continue;
        }
        let version = query(h, QUERY_HASH)? as u64;
        let err = query(h, QUERY_ERR)?;
        if query(h, QUERY_REV)? != rev {
            continue;
        }
        if owned()? != h || err == 2 {
            return Err(error("Применение настроек не подтверждено"));
        }
        if version != s.revision() {
            return Err(error("Применена другая конфигурация"));
        }
        if err != 0 {
            if required {
                return Err(error("Применено частично: словарь недоступен"));
            }
            eprintln!("Настройки применены. Замены отключены: проверьте Words.json");
        }
        return Ok(());
    }
    Err(error("Применение не подтверждено, проверьте status"))
}
fn notify(msg: u32) -> io::Result<()> {
    let h = owned()?;
    if h.is_null() {
        return Err(error("Не запущено"));
    }
    if unsafe { PostMessageW(h, msg, 0, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn confirm(prompt: &str) -> io::Result<()> {
    println!("{prompt} Введите ДА для подтверждения:");
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if answer.trim() != "ДА" {
        return Err(error("Отменено"));
    }
    Ok(())
}
fn number<T: std::str::FromStr + PartialOrd + Default>(v: &str, max: T) -> io::Result<T> {
    v.parse()
        .ok()
        .filter(|n| *n >= T::default() && *n <= max)
        .ok_or_else(|| error("Недопустимое число"))
}
fn boolean(v: &str) -> io::Result<bool> {
    match v {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(error("on | off")),
    }
}
fn list(items: &mut Vec<String>, action: &str, file: &str) -> io::Result<()> {
    let pos = items
        .iter()
        .position(|v| v.to_lowercase() == file.to_lowercase());
    match (action, pos) {
        ("add", None)
            if std::path::Path::new(file).is_absolute()
                && file.to_ascii_lowercase().ends_with(".exe") =>
        {
            items.push(file.into())
        }
        ("remove", Some(i)) => {
            items.remove(i);
        }
        _ => return Err(error("Проверьте полный путь EXE и список")),
    }
    Ok(())
}
// Words has no tray. Keep the shell out of the resident process when only
// the explicit registry command needs it.
type Execute = unsafe extern "system" fn(
    HWND,
    *const u16,
    *const u16,
    *const u16,
    *const u16,
    i32,
) -> HINSTANCE;
#[cfg(not(feature = "flags"))]
unsafe fn with_editor(call: impl FnOnce(Execute) -> io::Result<()>) -> io::Result<()> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    let shell = LoadLibraryExW(
        wide("shell32.dll").as_ptr(),
        null_mut(),
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    );
    if shell.is_null() {
        return Err(io::Error::last_os_error());
    }
    let result = if let Some(proc) = GetProcAddress(shell, c"ShellExecuteW".as_ptr().cast()) {
        // GetProcAddress returns an untyped function pointer; Execute matches ShellExecuteW.
        let execute = std::mem::transmute::<unsafe extern "system" fn() -> isize, Execute>(proc);
        call(execute)
    } else {
        Err(io::Error::last_os_error())
    };
    FreeLibrary(shell);
    result
}
#[cfg(feature = "flags")]
unsafe fn with_editor(call: impl FnOnce(Execute) -> io::Result<()>) -> io::Result<()> {
    call(windows_sys::Win32::UI::Shell::ShellExecuteW)
}
unsafe fn run_editor(execute: Execute) -> io::Result<()> {
    let path = wide(&system().join("regedit.exe").to_string_lossy());
    if execute(
        null_mut(),
        wide("open").as_ptr(),
        path.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as usize
        <= 32
    {
        return Err(error("Не удалось открыть редактор реестра"));
    }
    Ok(())
}
#[test]
fn editor_contract() {
    unsafe extern "system" fn stub<const CODE: usize>(
        h: HWND,
        verb: *const u16,
        file: *const u16,
        args: *const u16,
        dir: *const u16,
        mode: i32,
    ) -> HINSTANCE {
        let open = wide("open");
        let path = wide(&system().join("regedit.exe").to_string_lossy());
        if h.is_null()
            && args.is_null()
            && dir.is_null()
            && mode == SW_SHOWNORMAL
            && std::slice::from_raw_parts(verb, open.len()) == open
            && std::slice::from_raw_parts(file, path.len()) == path
        {
            std::ptr::without_provenance_mut(CODE)
        } else {
            null_mut()
        }
    }
    assert!(system().join("regedit.exe").is_file());
    unsafe {
        with_editor(|_| Ok(())).unwrap();
        assert!(run_editor(stub::<32>).is_err());
        run_editor(stub::<33>).unwrap();
    }
}
fn help() {
    println!("{NAME} v{}\nstart | run | stop | status | reload | show | enable on/off\ngame on/off | games add/remove EXE | startup on/off\nhotkeys | advanced | registry toggle/response | delay [0..2000]",env!("LAYOUTFLAG_VERSION"));
    #[cfg(feature = "flags")]
    println!("mode 0..3 | gap 0..120 | flip on/off | preview | sound on/off | volume 0..100 | tone soft/system/FILE.wav | play");
    #[cfg(feature = "words")]
    println!("replace on/off | apps add/remove EXE | search on/off | words [init] | put KEY VALUE | edit OLD NEW VALUE | delete KEY");
}
pub fn main() -> io::Result<()> {
    let exe = env::current_exe()?;
    let dir = exe.parent().unwrap();
    let args: Vec<_> = env::args().skip(1).collect();
    let a: Vec<_> = args.iter().map(String::as_str).collect();
    let boot = format!("\"{}\" start", exe.display());
    match a.as_slice() {
        ["help" | "--help" | "-h"] => {
            help();
            return Ok(());
        }
        ["run"] => return unsafe { launch() },
        [] | ["start"] => {
            if !owned()?.is_null() {
                return Err(error("Уже запущено"));
            }
            // Do not keep pipes from the caller's shell open in the resident process.
            let mut info = PROCESS_INFORMATION::default();
            let startup = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                ..Default::default()
            };
            let mut line = wide(&format!("\"{}\" run", exe.display()));
            unsafe {
                if CreateProcessW(
                    wide(&exe.to_string_lossy()).as_ptr(),
                    line.as_mut_ptr(),
                    null(),
                    null(),
                    0,
                    CREATE_NO_WINDOW,
                    null(),
                    null(),
                    &startup,
                    &mut info,
                ) == 0
                {
                    return Err(io::Error::last_os_error());
                }
                CloseHandle(info.hThread);
            }
            for _ in 0..100 {
                if unsafe { WaitForSingleObject(info.hProcess, 25) } != WAIT_TIMEOUT {
                    unsafe {
                        CloseHandle(info.hProcess);
                    }
                    return Err(error("Процесс завершился при запуске"));
                }
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(window(), &mut pid);
                }
                if pid == info.dwProcessId && query(window(), QUERY_REV).is_ok_and(|v| v != 0) {
                    unsafe {
                        CloseHandle(info.hProcess);
                    }
                    println!("{NAME}: PID {pid}");
                    return Ok(());
                }
            }
            unsafe {
                CloseHandle(info.hProcess);
            }
            return Err(error("Запуск не подтверждён"));
        }
        ["stop"] => {
            notify(EXIT)?;
            for _ in 0..100 {
                thread::sleep(Duration::from_millis(20));
                if window().is_null() {
                    return Ok(());
                }
            }
            return Err(error("Выход не подтверждён"));
        }
        ["status"] => {
            let mut pid = 0;
            let h = owned()?;
            if !h.is_null() {
                unsafe {
                    GetWindowThreadProcessId(h, &mut pid);
                }
            }
            println!(
                "{NAME} v{} PID={pid} startup={}",
                env!("LAYOUTFLAG_VERSION"),
                reg_get(RUN, NAME).as_ref() == Some(&boot)
            );
            if !h.is_null() {
                let (revision, code) = status_snapshot(|msg| query(h, msg))?;
                println!("revision={revision} error={code}");
            }
            match Settings::load(dir) {
                Err(e) => eprintln!("LayoutFlag.ini: {e}"),
                #[cfg(feature = "words")]
                Ok(s) if s.dictionary_error.is_some() => {
                    let reason = s.dictionary_error.unwrap_or_default();
                    eprintln!("Words.json: {}", reason.trim_start_matches("Words.json: "))
                }
                _ => {}
            }
            return Ok(());
        }
        ["startup", v] => {
            let old = reg_get(RUN, NAME);
            if old.as_ref().is_some_and(|s| s != &boot) {
                return Err(error("Автозапуск занят другой копией"));
            }
            return if boolean(v)? {
                if let Some(other) = startup_conflict(NAME) {
                    return Err(error(format!("Сначала отключите автозапуск {other}")));
                }
                reg_set(RUN, NAME, Some(&boot))
            } else if old.is_some() {
                reg_set(RUN, NAME, None)
            } else {
                Ok(())
            };
        }
        ["delay"] => {
            println!(
                "{DELAY}={:?} Flags={:?}",
                reg_get(RESPONSE, DELAY),
                reg_get(RESPONSE, "Flags")
            );
            return Ok(());
        }
        ["delay", v] => {
            let n = number(v, 2000u32)?.to_string();
            let old = reg_get(RESPONSE, DELAY).ok_or_else(|| error("Недоступно"))?;
            confirm(&format!("Фильтрация всех клавиш: {old} → {n} мс."))?;
            reg_set(RESPONSE, DELAY, Some(&n))?;
            if reg_get(RESPONSE, DELAY) != Some(n) {
                return Err(error("Запись не подтверждена"));
            }
            return Ok(());
        }
        ["hotkeys"] => {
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
        ["advanced"] => {
            Command::new(system().join("explorer.exe"))
                .arg("ms-settings:typing-advanced")
                .spawn()?;
            return Ok(());
        }
        ["registry", key @ ("toggle" | "response")] => {
            let path = if *key == "toggle" { TOGGLE } else { RESPONSE };
            let full = format!("HKEY_CURRENT_USER\\{path}");
            println!("{full}");
            if unsafe { FindWindowW(wide("RegEdit_RegEdit").as_ptr(), null()) }.is_null() {
                reg_set(
                    r"Software\Microsoft\Windows\CurrentVersion\Applets\Regedit",
                    "LastKey",
                    Some(&full),
                )?;
                unsafe {
                    with_editor(|execute| run_editor(execute))?;
                }
            }
            return Ok(());
        }
        #[cfg(feature = "flags")]
        ["preview"] => return notify(PREVIEW),
        _ => {}
    }
    if a.iter().any(|v| v.contains(['\r', '\n']))
        || (!matches!(a.first(), Some(&"put" | &"edit")) && a.iter().any(|v| v.contains('|')))
    {
        return Err(error("Недопустимый символ"));
    }
    if a == ["show"] {
        print!("{}", fs::read_to_string(dir.join("LayoutFlag.ini"))?);
        return Ok(());
    }
    if a == ["reload"] {
        return match Settings::load(dir) {
            Ok(s) => reload(&s, true),
            Err(e) => {
                notify(RELOAD)?;
                Err(e)
            }
        };
    }
    let readonly = matches!(a.as_slice(), ["words"] | ["play"]);
    let guard = if readonly {
        None
    } else {
        owned()?;
        Some(crate::storage::lock(dir)?)
    };
    #[cfg(feature = "words")]
    let mut guard = guard;
    let mut s = Settings::load(dir)?;
    #[cfg(feature = "words")]
    let fresh = s.fresh() && !dir.join("Words.json").try_exists()?;
    #[cfg(feature = "words")]
    if fresh && !readonly && a != ["words", "init"] {
        s.dictionary_error = None;
        s.set_words(serde_json::from_str(include_str!("../default.json"))?)?;
    }
    match a.as_slice() {
        ["enable", v] => s.enabled = boolean(v)?,
        ["game", v] => s.game = boolean(v)?,
        ["games", op, file] => list(&mut s.games, op, file)?,
        #[cfg(feature = "flags")]
        ["mode", v] => s.mode = number(v, 3)?,
        #[cfg(feature = "flags")]
        ["gap", v] => s.gap = number(v, 120)?,
        #[cfg(feature = "flags")]
        ["flip", v] => s.flip = boolean(v)?,
        #[cfg(feature = "flags")]
        ["sound", v] => s.sound = boolean(v)?,
        #[cfg(feature = "flags")]
        ["volume", v] => s.volume = number(v, 100)?,
        #[cfg(feature = "flags")]
        ["tone", v] => {
            s.tone = match *v {
                "soft" => String::new(),
                "system" => "@system".into(),
                file if !file.contains(['/', '\\', ':'])
                    && file.to_lowercase().ends_with(".wav")
                    && dir.join("Sounds").join(file).is_file() =>
                {
                    file.into()
                }
                _ => return Err(error("Проверьте файл в Sounds")),
            }
        }
        #[cfg(feature = "flags")]
        ["play"] => {
            let mut p = audio::Player::default();
            p.play(dir, &s, true)?;
            return Ok(());
        }
        #[cfg(feature = "words")]
        ["replace", v] => {
            s.replace = boolean(v)?;
            if s.replace {
                s.require_words()?;
            }
        }
        #[cfg(feature = "words")]
        ["apps", op, file] => list(&mut s.apps, op, file)?,
        #[cfg(feature = "words")]
        ["search", v] => {
            let add = boolean(v)?;
            let path = search_path();
            if input::listed(&s.apps, &path.to_lowercase()) != add {
                list(&mut s.apps, if add { "add" } else { "remove" }, &path)?;
            }
        }
        #[cfg(feature = "words")]
        ["words"] => {
            s.require_words()?;
            for (i, (k, v)) in s.words.iter().enumerate() {
                println!("{}\t{k}\t{v}", i + 1);
            }
            println!("Всего: {}", s.words.len());
            return Ok(());
        }
        #[cfg(feature = "words")]
        ["words", "init"] => {
            s.init_words(dir)?;
            drop(guard);
            return reload(&s, false);
        }
        #[cfg(feature = "words")]
        ["put", _, _] | ["edit", _, _, _] | ["delete", _] => {
            s.require_words()?;
            let mut m = (*s.words).clone();
            match a.as_slice() {
                ["put", k, v] => {
                    let lower = k.to_lowercase();
                    let key = m
                        .keys()
                        .find(|old| old.to_lowercase() == lower)
                        .cloned()
                        .unwrap_or_else(|| k.to_string());
                    if key != *k {
                        drop(guard.take());
                        confirm(&format!("Обновить «{key}», сохранив написание и позицию?"))?;
                        guard = Some(crate::storage::lock(dir)?);
                    }
                    m.insert(key, (*v).into());
                }
                ["edit", old, new, v] => {
                    if !m.contains_key(*old) || (old != new && m.contains_key(*new)) {
                        return Err(error("Проверьте ключи"));
                    }
                    m = m
                        .into_iter()
                        .map(|(k, value)| {
                            if k == *old {
                                (new.to_string(), (*v).into())
                            } else {
                                (k, value)
                            }
                        })
                        .collect();
                }
                ["delete", k] => {
                    m.shift_remove(*k).ok_or_else(|| error("Нет записи"))?;
                    drop(guard.take());
                    confirm(&format!("Удалить {k}?"))?;
                    guard = Some(crate::storage::lock(dir)?);
                }
                _ => unreachable!(),
            }
            s.set_words(m)?;
            s.check_snapshot(dir)?;
            s.save_words(dir)?;
            drop(guard);
            return reload(&s, false);
        }
        _ => {
            help();
            return Err(error("Проверьте команду"));
        }
    }
    #[cfg(feature = "words")]
    if fresh {
        s.save_words(dir)?;
    }
    s.save(dir)?;
    drop(guard);
    reload(&s, false)
}
#[test]
fn status_does_not_mix_revisions() {
    let mut replies = [
        (QUERY_REV, 1),
        (QUERY_ERR, 1),
        (QUERY_REV, 2),
        (QUERY_REV, 2),
        (QUERY_ERR, 1),
        (QUERY_REV, 2),
    ]
    .into_iter();
    let pair = status_snapshot(|msg| {
        let (expected, value) = replies.next().unwrap();
        assert_eq!(msg, expected);
        Ok(value)
    })
    .unwrap();
    assert_eq!(pair, (2, 1));
    let mut rev = 0;
    assert!(status_snapshot(|_| {
        rev += 1;
        Ok(rev)
    })
    .is_err());
    assert_eq!(rev, 12);
}
#[cfg(feature = "flags")]
#[test]
fn renamed_console_hint() {
    let path = std::path::Path::new(r"C:\Test\Копия & 100% !.exe");
    let block = console_environment(path).unwrap();
    let text = String::from_utf16(&block).unwrap();
    assert!(text.ends_with("\0\0"));
    assert_eq!(
        text.split('\0')
            .filter(|s| s.starts_with("LAYOUTFLAG_EXE="))
            .collect::<Vec<_>>(),
        ["LAYOUTFLAG_EXE=Копия & 100% !.exe"]
    );
}
#[test]
fn bounds() {
    assert!(number("-1", 120).is_err());
    assert!(number("121", 120).is_err());
    assert_eq!(number("0", 120).unwrap(), 0);
    assert!(boolean("oops").is_err());
}

#[cfg(all(test, feature = "words", not(feature = "flags")))]
#[test]
fn hidden_resident() {
    let dir = PathBuf::from("target").join(format!("resident-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut s = Settings::start(&dir).unwrap();
    let root = dir.clone();
    let initial = s.clone();
    let worker = thread::spawn(move || unsafe { run_instance(root, initial, &wide(NAME)) });
    for _ in 0..100 {
        if !window().is_null() && query(window(), QUERY_REV).is_ok_and(|v| v > 0) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    let h = owned().unwrap();
    assert!(!h.is_null());
    let old = s.clone();
    s.enabled = false;
    s.save(&dir).unwrap();
    assert!(reload(&old, true).is_err());
    reload(&s, true).unwrap();
    fs::write(dir.join("Words.json"), "{").unwrap();
    let broken = Settings::load(&dir).unwrap();
    assert!(reload(&broken, true).is_err());
    assert_eq!(query(h, QUERY_ERR).unwrap(), 1);
    fs::write(dir.join("Words.json"), "{}").unwrap();
    let restored = Settings::load(&dir).unwrap();
    reload(&restored, true).unwrap();
    let repeats = if std::env::var_os("LF_STRESS").is_some() {
        2000
    } else {
        100
    };
    let before = query(h, QUERY_REV).unwrap();
    for _ in 0..repeats {
        reload(&restored, true).unwrap();
    }
    assert_eq!(query(h, QUERY_REV).unwrap() - before, repeats);
    assert_eq!(query(h, QUERY_ERR).unwrap(), 0);
    notify(EXIT).unwrap();
    for _ in 0..100 {
        if worker.is_finished() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(worker.is_finished());
    worker.join().unwrap().unwrap();
    fs::remove_dir_all(dir).unwrap();
}
