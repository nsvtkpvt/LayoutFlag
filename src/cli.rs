use super::*;
use std::{env, fs, process::Command, thread, time::Duration};
const NAME: &str = env!("EDITION");
fn window() -> HWND {
    unsafe { FindWindowW(wide(NAME).as_ptr(), wide("LayoutFlag").as_ptr()) }
}
fn notify(msg: u32) -> io::Result<()> {
    let h = window();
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
fn help() {
    println!("{NAME} v{}\nstart | run | stop | status | reload | show | enable on/off\ngame on/off | games add/remove EXE | startup on/off\nhotkeys | advanced | registry toggle/response | delay [0..2000]",env!("LAYOUTFLAG_VERSION"));
    #[cfg(feature = "flags")]
    println!("mode 0..3 | gap 0..120 | flip on/off | preview | sound on/off | volume 0..100 | tone soft/system/FILE.wav | play");
    #[cfg(feature = "words")]
    println!("replace on/off | apps add/remove EXE | search on/off | words | put KEY VALUE | edit OLD NEW VALUE | delete KEY");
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
            if !window().is_null() {
                return Err(error("Уже запущено"));
            }
            Settings::load(dir)?;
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
                CloseHandle(info.hProcess);
            }
            for _ in 0..100 {
                thread::sleep(Duration::from_millis(25));
                let mut pid = 0;
                unsafe {
                    GetWindowThreadProcessId(window(), &mut pid);
                }
                if pid == info.dwProcessId {
                    println!("{NAME}: PID {pid}");
                    return Ok(());
                }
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
            let h = window();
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
            return Ok(());
        }
        ["startup", v] => {
            let old = reg_get(RUN, NAME);
            if old.as_ref().is_some_and(|s| s != &boot) {
                return Err(error("Автозапуск занят другой копией"));
            }
            return if boolean(v)? {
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
                Command::new(system().join("regedit.exe")).spawn()?;
            }
            return Ok(());
        }
        #[cfg(feature = "flags")]
        ["preview"] => return notify(PREVIEW),
        _ => {}
    }
    if a.iter().any(|v| v.contains(['\r', '\n', '|'])) {
        return Err(error("Недопустимый символ"));
    }
    let mut s = Settings::load(dir)?;
    match a.as_slice() {
        ["show"] => {
            print!("{}", fs::read_to_string(dir.join("LayoutFlag.ini"))?);
            return Ok(());
        }
        ["reload"] => return notify(RELOAD),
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
        ["replace", v] => s.replace = boolean(v)?,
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
            for (i, (k, v)) in s.words.iter().enumerate() {
                println!("{}\t{k}\t{v}", i + 1);
            }
            println!("Всего: {}", s.words.len());
            return Ok(());
        }
        #[cfg(feature = "words")]
        ["put", _, _] | ["edit", _, _, _] | ["delete", _] => {
            let mut m = (*s.words).clone();
            match a.as_slice() {
                ["put", k, v] => {
                    m.insert(k.to_string(), (*v).into());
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
                    m.remove(*k).ok_or_else(|| error("Нет записи"))?;
                    confirm(&format!("Удалить {k}?"))?;
                }
                _ => unreachable!(),
            }
            s.set_words(m)?;
            s.save_words(dir)?;
            if !window().is_null() {
                notify(RELOAD)?;
            }
            return Ok(());
        }
        _ => {
            help();
            return Err(error("Проверьте команду"));
        }
    }
    s.save(dir)?;
    if !window().is_null() {
        notify(RELOAD)?;
    }
    Ok(())
}
#[test]
fn bounds() {
    assert!(number("-1", 120).is_err());
    assert!(number("121", 120).is_err());
    assert_eq!(number("0", 120).unwrap(), 0);
    assert!(boolean("oops").is_err());
}
