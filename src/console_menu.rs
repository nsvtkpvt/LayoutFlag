use super::*;
use std::io::Write;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Games,
    #[cfg(feature = "flags")]
    Flags,
    #[cfg(feature = "words")]
    Words,
    Tools,
}
use Page::*;
enum Action {
    Open(Page),
    Run(&'static [&'static str]),
    Path(&'static str, &'static str),
    Remove(&'static str, String),
    #[cfg(feature = "flags")]
    Value(&'static str, &'static str),
    #[cfg(feature = "words")]
    Entry(&'static str),
}
use Action::*;
type Items = Vec<(String, Action)>;
fn toggle(
    items: &mut Items,
    name: &str,
    enabled: bool,
    on: &'static [&'static str],
    off: &'static [&'static str],
) {
    let (state, cmd) = if enabled {
        ("вкл. → выключить", off)
    } else {
        ("выкл. → включить", on)
    };
    items.push((format!("{name}: {state}"), Run(cmd)));
}
fn paths(items: &mut Items, key: &'static str, label: &'static str, paths: &[String]) {
    items.push((format!("Добавить {label}"), Path(key, label)));
    for path in paths {
        items.push((
            format!("Убрать из списка: {path}"),
            Remove(key, path.clone()),
        ));
    }
}
fn screen(
    page: Page,
    settings: &io::Result<Settings>,
    boot: &str,
    _dir: &std::path::Path,
) -> Items {
    println!("\n=== {NAME}  v{} ===", env!("LAYOUTFLAG_VERSION"));
    let mut items = Items::new();
    if page == Home {
        match owned() {
            Ok(h) if h.is_null() => {
                println!("Фоновый процесс остановлен");
                items.push(("Запустить в фоне".into(), Run(&["start"])));
            }
            Ok(h) => {
                println!("Фоновый процесс запущен");
                match status_snapshot(|msg| query(h, msg)) {
                    Ok((_, 0)) => (),
                    Ok((_, 1)) => println!("Автозамена недоступна. Проверьте словарь."),
                    _ => println!("Проверьте состояние программы и примените настройки заново."),
                }
                items.push(("Остановить фоновый процесс".into(), Run(&["stop"])));
            }
            Err(e) => {
                println!("{e}");
                items.push(("Проверить экземпляр".into(), Run(&["status"])));
            }
        }
        if let Ok(s) = settings {
            items.push((
                if s.enabled {
                    "Приостановить функции"
                } else {
                    "Возобновить функции"
                }
                .into(),
                Run(if s.enabled {
                    &["enable", "off"]
                } else {
                    &["enable", "on"]
                }),
            ));
        } else {
            items.push(("Проверить настройки".into(), Run(&["status"])));
        }
        #[cfg(feature = "flags")]
        items.push(("Флаги и звук".into(), Open(Flags)));
        #[cfg(feature = "words")]
        items.push(("Автозамена и словарь".into(), Open(Words)));
        items.push(("Игровой режим".into(), Open(Games)));
        toggle(
            &mut items,
            "Автозапуск",
            reg_get(RUN, NAME).as_deref() == Some(boot),
            &["startup", "on"],
            &["startup", "off"],
        );
        items.push(("Применить изменения из файлов".into(), Run(&["reload"])));
        items.push(("Состояние, настройки и справка".into(), Open(Tools)));
    }
    if page == Tools {
        return vec![
            ("Проверить состояние".into(), Run(&["status"])),
            ("Показать настройки INI".into(), Run(&["show"])),
            ("Горячие клавиши Windows".into(), Run(&["hotkeys"])),
            (
                "Дополнительные параметры ввода Windows".into(),
                Run(&["advanced"]),
            ),
            ("Список команд".into(), Run(&["help"])),
        ];
    }
    let s = match settings {
        Ok(s) => s,
        Err(e) => {
            println!("Исправьте LayoutFlag.ini: {e}");
            return items;
        }
    };
    match page {
        Games => {
            println!("Игровой режим · пауза в выбранных играх");
            toggle(
                &mut items,
                "Игровой сон",
                s.game,
                &["game", "on"],
                &["game", "off"],
            );
            paths(&mut items, "games", "игру", &s.games);
        }
        #[cfg(feature = "flags")]
        Flags => {
            let modes = [
                "текстовый курсор",
                "каретка",
                "мышь при вводе",
                "мышь над активным полем",
            ];
            println!("Флаги и звук · выбран режим {} ({})", s.mode, modes[s.mode]);
            items.push((
                "Изменить режим флага".into(),
                Value(
                    "mode",
                    "0 — текстовый курсор, 1 — каретка или край поля, 2 — мышь при вводе, 3 — мышь над полем",
                ),
            ));
            items.push((
                format!("Отступ: {} пикс.", s.gap),
                Value("gap", "Отступ (0–120)"),
            ));
            toggle(
                &mut items,
                "Перенос у края экрана",
                s.flip,
                &["flip", "on"],
                &["flip", "off"],
            );
            items.push(("Показать флаг у мыши".into(), Run(&["preview"])));
            toggle(
                &mut items,
                "Звук",
                s.sound,
                &["sound", "on"],
                &["sound", "off"],
            );
            items.push((
                format!("Громкость: {}%", s.volume),
                Value("volume", "Громкость (0–100)"),
            ));
            let tone = match s.tone.as_str() {
                "" => "мягкий",
                "@system" => "системный",
                x => x,
            };
            items.push((
                format!("Обычный сигнал: {tone}"),
                Value("tone", "1 — мягкий, 2 — системный или имя WAV из Sounds"),
            ));
            items.push(("Прослушать обычный сигнал".into(), Run(&["play"])));
            items.push((
                format!("Прозрачность флага у курсора: {}%", s.transparency),
                Value(
                    "opacity",
                    "Прозрачность флага (0 — непрозрачный, 90 — едва видимый)",
                ),
            ));
            items.push((
                format!("Прозрачность значка в трее: {}%", s.tray_transparency),
                Value(
                    "tray-opacity",
                    "Прозрачность значка (0 — непрозрачный, 90 — едва видимый)",
                ),
            ));
            items.push((
                format!("Скорость голосов: {}%", s.voice_speed),
                Value(
                    "voice-speed",
                    "Скорость обоих голосов (50–200, 100 — как в файле)",
                ),
            ));
            items.push(("Прослушать РУС".into(), Run(&["play", "ru"])));
            items.push(("Прослушать ENG".into(), Run(&["play", "en"])));
        }
        #[cfg(feature = "words")]
        Words => {
            println!("Автозамена · только в разрешённых приложениях");
            if let Some(reason) = &s.dictionary_error {
                println!("{reason}");
            }
            toggle(
                &mut items,
                "Автозамена",
                s.replace,
                &["replace", "on"],
                &["replace", "off"],
            );
            let search = search_path().to_lowercase();
            toggle(
                &mut items,
                "Поиск Windows",
                input::listed(&s.apps, &search),
                &["search", "on"],
                &["search", "off"],
            );
            items.push((
                format!("Показать словарь (записей: {})", s.words.len()),
                Run(&["words"]),
            ));
            items.push(("Добавить запись".into(), Entry("put")));
            items.push(("Изменить запись".into(), Entry("edit")));
            items.push(("Удалить запись".into(), Entry("delete")));
            if s.can_init_words(_dir) {
                items.push((
                    "Создать стандартный словарь".into(),
                    Run(&["words", "init"]),
                ));
            }
            paths(&mut items, "apps", "приложение", &s.apps);
        }
        _ => (),
    }
    items
}

fn line(prompt: &str) -> io::Result<Option<String>> {
    print!("{prompt}: ");
    io::stdout().flush()?;
    let mut value = String::new();
    if io::stdin().read_line(&mut value)? == 0 {
        return Ok(None);
    }
    Ok(Some(value.trim_end_matches(['\r', '\n']).to_owned()))
}
fn field(prompt: &str) -> io::Result<String> {
    line(&format!("{prompt} (Enter — отмена)"))?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| error("Отменено"))
}
fn execute(action: Action) -> io::Result<()> {
    match action {
        Open(_) => unreachable!(),
        Run(cmd) => {
            if cmd == ["stop"] {
                confirm("Остановить программу в фоне?")?;
            }
            dispatch(cmd)
        }
        Path(key, label) => {
            let path = field(&format!("Добавить {label} — полный путь к EXE"))?;
            dispatch(&[key, "add", path.trim().trim_matches('"')])
        }
        Remove(key, path) => {
            confirm(&format!("Убрать {path} из списка?"))?;
            dispatch(&[key, "remove", &path])
        }
        #[cfg(feature = "flags")]
        Value(key, prompt) => {
            let v = field(prompt)?;
            let value = match (key, v.trim()) {
                ("tone", "1") => "soft",
                ("tone", "2") => "system",
                (_, x) => x,
            };
            dispatch(&[key, value])
        }
        #[cfg(feature = "words")]
        Entry(op) => {
            let key = field("Ключ словаря")?;
            if op == "delete" {
                return dispatch(&[op, &key]);
            }
            if op == "edit" {
                let current = Settings::load(env::current_exe()?.parent().unwrap())?;
                current.require_words()?;
                if !current.words.contains_key(&key) {
                    return Err(error("Нет записи"));
                }
                let new = line("Новый ключ (Enter — оставить прежний)")?
                    .ok_or_else(|| error("Отменено"))?;
                let new = if new.is_empty() { &key } else { &new };
                return dispatch(&[op, &key, new, &field("Текст замены")?]);
            }
            dispatch(&["insert", &key, &field("Текст замены")?])
        }
    }
}
pub(super) fn run() -> io::Result<()> {
    let exe = env::current_exe()?;
    let boot = format!("\"{}\" start", exe.display());
    let mut page = Home;
    let dir = exe.parent().unwrap();
    let mut settings = Settings::load(dir);
    loop {
        let mut items = screen(page, &settings, &boot, dir);
        for (i, (label, _)) in items.iter().enumerate() {
            println!("  {}. {label}", i + 1);
        }
        println!(
            "  0. {}",
            if page == Home {
                "Закрыть меню, не меняя работу программы"
            } else {
                "Назад"
            }
        );
        let Some(choice) = line("Введите номер и нажмите Enter")? else {
            return Ok(());
        };
        match choice.trim().parse::<usize>() {
            Ok(0) if page == Home => return Ok(()),
            Ok(0) => page = Home,
            Ok(n) if n <= items.len() => match items.swap_remove(n - 1).1 {
                Open(next) => page = next,
                action => {
                    match execute(action) {
                        Ok(()) => println!("Готово."),
                        Err(e) => println!("{e}"),
                    }
                    settings = Settings::load(dir);
                }
            },
            _ => println!("Выберите номер из списка."),
        }
    }
}
