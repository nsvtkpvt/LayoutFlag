#[cfg(feature = "words")]
use serde_json::{Map, Value};
#[cfg(feature = "words")]
use std::{collections::HashMap, sync::Arc};
use std::{
    io,
    path::{Path, PathBuf},
};

pub const RESPONSE: &str = r"Control Panel\Accessibility\Keyboard Response";
pub const DELAY: &str = "DelayBeforeAcceptance";
pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const TOGGLE: &str = r"Keyboard Layout\Toggle";
#[cfg(feature = "words")]
pub fn search_path() -> String {
    system()
        .join(r"SystemApps\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe")
        .display()
        .to_string()
}
pub fn system() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}
pub fn error(s: impl ToString) -> io::Error {
    io::Error::other(s.to_string())
}
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn decode(s: &[u16]) -> String {
    String::from_utf16_lossy(s.split(|c| *c == 0).next().unwrap_or_default())
}
pub fn reg_get(path: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::*;
    let mut buf = [0u16; 4096];
    let mut len = 8192u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    (code == 0).then(|| decode(&buf))
}
pub fn reg_set(path: &str, name: &str, value: Option<&str>) -> io::Result<()> {
    use windows_sys::Win32::System::Registry::*;
    let path = wide(path);
    let name = wide(name);
    let code = unsafe {
        if let Some(value) = value {
            let data = wide(value);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                path.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), name.as_ptr())
        }
    };
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    ini_rev: Option<u64>,
    #[cfg(feature = "words")]
    words_rev: Option<u64>,
    #[cfg(feature = "words")]
    pub dictionary_error: Option<String>,
    pub mode: usize,
    pub enabled: bool,
    pub sound: bool,
    pub volume: u8,
    #[cfg(feature = "flags")]
    pub voice_speed: u8,
    pub tone: String,
    pub flip: bool,
    pub gap: i32,
    #[cfg(feature = "flags")]
    pub transparency: u8,
    #[cfg(feature = "flags")]
    pub tray_transparency: u8,
    pub replace: bool,
    pub apps: Vec<String>,
    pub game: bool,
    pub games: Vec<String>,
    #[cfg(feature = "words")]
    pub words: Arc<Map<String, Value>>,
    #[cfg(feature = "words")]
    pub lookup: Arc<HashMap<String, String>>,
    extra: Vec<String>,
}
#[cfg(feature = "flags")]
pub fn voice_speed(value: &str) -> io::Result<u8> {
    value
        .parse()
        .ok()
        .filter(|n| (50..=200).contains(n))
        .ok_or_else(|| error("VoiceSpeed: укажите скорость от 50 до 200 %"))
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            ini_rev: None,
            #[cfg(feature = "words")]
            words_rev: None,
            #[cfg(feature = "words")]
            dictionary_error: None,
            mode: 0,
            enabled: true,
            sound: false,
            volume: 45,
            #[cfg(feature = "flags")]
            voice_speed: 100,
            tone: String::new(),
            flip: true,
            gap: 12,
            #[cfg(feature = "flags")]
            transparency: 0,
            #[cfg(feature = "flags")]
            tray_transparency: 0,
            replace: false,
            apps: vec![],
            game: false,
            games: vec![],
            #[cfg(feature = "words")]
            words: Default::default(),
            #[cfg(feature = "words")]
            lookup: Default::default(),
            extra: vec![],
        }
    }
}
fn paths(s: &str) -> Vec<String> {
    s.split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}
use crate::storage::{fingerprint, read, write};
#[cfg(feature = "words")]
fn parse_words(data: &str) -> io::Result<Map<String, Value>> {
    use serde::de::{Deserializer, Error, MapAccess, Visitor};
    struct Pairs;
    impl<'de> Visitor<'de> for Pairs {
        type Value = Map<String, Value>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("объект со строковыми значениями")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut input: A) -> Result<Self::Value, A::Error> {
            let mut out = Map::new();
            while let Some((key, value)) = input.next_entry::<String, String>()? {
                if out.insert(key, value.into()).is_some() {
                    return Err(A::Error::custom("Повтор ключа"));
                }
            }
            Ok(out)
        }
    }
    let mut de = serde_json::Deserializer::from_str(data.trim_start_matches('\u{feff}'));
    de.deserialize_map(Pairs)
        .and_then(|v| de.end().map(|_| v))
        .map_err(|e| error(format!("Words.json: {e}")))
}
impl Settings {
    #[cfg(not(feature = "gui"))]
    pub fn revision(&self) -> u64 {
        let rev = self.ini_rev.unwrap_or_default();
        #[cfg(feature = "words")]
        let rev = rev ^ self.words_rev.unwrap_or_default().rotate_left(17);
        rev
    }
    #[cfg(feature = "words")]
    pub fn check_snapshot(&self, dir: &Path) -> io::Result<()> {
        if read(&dir.join("LayoutFlag.ini"))?
            .as_deref()
            .map(fingerprint)
            != self.ini_rev
        {
            return Err(error("INI изменён. Перечитайте настройки"));
        }
        Ok(())
    }
    pub fn load(dir: &Path) -> io::Result<Self> {
        Self::read_settings(dir, false, None)
    }
    pub fn start(dir: &Path) -> io::Result<Self> {
        let _lock = crate::storage::lock(dir)?;
        Self::read_settings(dir, true, None)
    }
    #[cfg(not(feature = "gui"))]
    pub fn refreshed(&self, dir: &Path) -> io::Result<Self> {
        Self::read_settings(dir, false, Some(self))
    }
    fn read_settings(dir: &Path, initialize: bool, _previous: Option<&Self>) -> io::Result<Self> {
        let mut s = Self::default();
        #[cfg(feature = "words")]
        let mut legacy = Map::new();
        let mut preserve = false;
        let ini = dir.join("LayoutFlag.ini");
        if let Some(data) = read(&ini)? {
            s.ini_rev = Some(fingerprint(&data));
            let mut seen = std::collections::BTreeMap::new();
            for line in data.trim_start_matches('\u{feff}').lines() {
                if line.trim() == "[Words]" {
                    preserve = true;
                    s.extra.push(line.into());
                    continue;
                }
                if preserve {
                    s.extra.push(line.into());
                    #[cfg(feature = "words")]
                    if let Some((k, v)) = line.split_once('=') {
                        if legacy
                            .insert(k.trim().to_owned(), Value::String(v.trim().to_owned()))
                            .is_some()
                        {
                            s.dictionary_error = Some("Повтор ключа [Words]".into());
                        }
                    }
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else {
                    s.extra.push(line.into());
                    continue;
                };
                let keys = [
                    "Mode",
                    "Enabled",
                    "Game",
                    "Games",
                    "Flip",
                    "Sound",
                    "Tone",
                    "Volume",
                    #[cfg(feature = "flags")]
                    "VoiceSpeed",
                    "Gap",
                    "Replace",
                    "Apps",
                    #[cfg(feature = "flags")]
                    "Transparency",
                    #[cfg(feature = "flags")]
                    "TrayTransparency",
                ];
                let Some(k) = keys
                    .into_iter()
                    .find(|key| key.eq_ignore_ascii_case(k.trim()))
                else {
                    s.extra.push(line.into());
                    continue;
                };
                let v = v.trim();
                if seen.insert(k, v).is_some_and(|old| old != v) {
                    return Err(error(format!("Конфликт параметра {k}")));
                }
                let yes = v.eq_ignore_ascii_case("true");
                // A CLI write serializes the whole INI, including settings of
                // other editions. Never silently normalize invalid scalar values.
                #[cfg(not(feature = "gui"))]
                {
                    let valid = match k {
                        "Mode" => v.parse::<usize>().is_ok_and(|n| n <= 3),
                        "Volume" => v.parse::<u8>().is_ok_and(|n| n <= 100),
                        "Gap" => v.parse::<i32>().is_ok_and(|n| (0..=120).contains(&n)),
                        "Enabled" | "Game" | "Flip" | "Sound" | "Replace" => {
                            yes || v.eq_ignore_ascii_case("false")
                        }
                        _ => true,
                    };
                    if !valid {
                        return Err(error(format!("Недопустимое значение параметра {k}")));
                    }
                }
                match k {
                    "Mode" => s.mode = v.parse().unwrap_or(0).min(3),
                    "Enabled" => s.enabled = yes,
                    "Game" => s.game = yes,
                    "Games" => s.games = paths(v),
                    "Flip" => s.flip = yes,
                    "Sound" => s.sound = yes,
                    "Tone" => s.tone = v.into(),
                    "Volume" => s.volume = v.parse().unwrap_or(45).min(100),
                    #[cfg(feature = "flags")]
                    "VoiceSpeed" => s.voice_speed = voice_speed(v)?,
                    "Gap" => s.gap = v.parse().unwrap_or(12).clamp(0, 120),
                    #[cfg(feature = "flags")]
                    "Transparency" | "TrayTransparency" => {
                        let n = v.parse::<u8>().ok().filter(|n| *n <= 90).ok_or_else(|| {
                            error(format!("{k}: укажите прозрачность от 0 до 90"))
                        })?;
                        if k == "Transparency" {
                            s.transparency = n;
                        } else {
                            s.tray_transparency = n;
                        }
                    }
                    "Replace" => s.replace = yes,
                    "Apps" => s.apps = paths(v),
                    _ => unreachable!(),
                }
            }
        }
        #[cfg(feature = "words")]
        {
            let file = dir.join("Words.json");
            let result = match read(&file) {
                Ok(Some(data)) => {
                    s.words_rev = Some(fingerprint(&data));
                    if let Some(old) = _previous.filter(|old| {
                        old.words_rev == s.words_rev && old.dictionary_error.is_none()
                    }) {
                        s.words = old.words.clone();
                        s.lookup = old.lookup.clone();
                        s.dictionary_error = None;
                        return Ok(s);
                    }
                    parse_words(&data)
                }
                Ok(None) if preserve => match s.dictionary_error.take() {
                    Some(e) => Err(error(e)),
                    None => Ok(legacy),
                },
                Ok(None) if initialize && s.ini_rev.is_none() => {
                    parse_words(include_str!("../default.json"))
                }
                Ok(None) => Err(error(
                    "Нет Words.json. Восстановите файл или создайте словарь явно",
                )),
                Err(e) => Err(e),
            };
            match result.and_then(|m| s.set_words(m)) {
                Err(e) => s.dictionary_error = Some(e.to_string()),
                Ok(()) => {
                    s.dictionary_error = None;
                    if initialize && s.words_rev.is_none() {
                        s.save_words(dir)?;
                    }
                }
            }
        }
        if initialize && s.ini_rev.is_none() {
            s.save(dir)?;
        }
        Ok(s)
    }
    #[cfg(feature = "words")]
    #[cfg(not(feature = "gui"))]
    pub fn fresh(&self) -> bool {
        self.ini_rev.is_none() && self.words_rev.is_none()
    }
    #[cfg(feature = "words")]
    pub fn require_words(&self) -> io::Result<()> {
        match &self.dictionary_error {
            Some(e) => Err(error(e)),
            None => Ok(()),
        }
    }
    #[cfg(feature = "words")]
    pub fn can_init_words(&self, dir: &Path) -> bool {
        self.words_rev.is_none()
            && !self.extra.iter().any(|l| l.trim() == "[Words]")
            && matches!(std::fs::symlink_metadata(dir.join("Words.json")),Err(e) if e.kind()==io::ErrorKind::NotFound)
    }
    #[cfg(feature = "words")]
    pub fn init_words(&mut self, dir: &Path) -> io::Result<()> {
        if !self.can_init_words(dir) {
            return Err(error("Словарь уже существует"));
        }
        self.set_words(parse_words(include_str!("../default.json"))?)?;
        self.dictionary_error = None;
        self.save_words(dir)
    }
    #[cfg(feature = "words")]
    pub fn set_words(&mut self, words: Map<String, Value>) -> io::Result<()> {
        let mut lookup = HashMap::with_capacity(words.len());
        for (k, v) in &words {
            let val = v
                .as_str()
                .ok_or_else(|| error("Замена должна быть строкой"))?;
            if k.is_empty()
                || !k.chars().all(is_word)
                || val.trim().is_empty()
                || val.contains(['\0', '\r', '\n'])
            {
                return Err(error("Проверьте ключ и текст замены"));
            }
            if lookup.insert(k.to_lowercase(), val.to_owned()).is_some() {
                return Err(error("Повтор слова без учёта регистра"));
            }
        }
        self.lookup = Arc::new(lookup);
        self.words = Arc::new(words);
        Ok(())
    }
    #[cfg(feature = "words")]
    pub fn save_words(&mut self, dir: &Path) -> io::Result<()> {
        self.require_words()?;
        self.words_rev = Some(write(
            &dir.join("Words.json"),
            self.words_rev,
            serde_json::to_string_pretty(&*self.words)? + "\n",
        )?);
        Ok(())
    }
    pub fn save(&mut self, dir: &Path) -> io::Result<()> {
        let b = |x: bool| if x { "True" } else { "False" };
        let mut data = format!(
            concat!(
                "Mode={}\r\nGame={}\r\nGames={}\r\nVolume={}\r\nFlip={}\r\n",
                "Tone={}\r\nSound={}\r\nEnabled={}\r\nReplace={}\r\nGap={}\r\nApps={}\r\n",
            ),
            self.mode,
            b(self.game),
            self.games.join("|"),
            self.volume,
            b(self.flip),
            self.tone,
            b(self.sound),
            b(self.enabled),
            b(self.replace),
            self.gap,
            self.apps.join("|"),
        );
        #[cfg(feature = "flags")]
        data.push_str(&format!(
            "Transparency={}\r\nTrayTransparency={}\r\nVoiceSpeed={}\r\n",
            self.transparency, self.tray_transparency, self.voice_speed
        ));
        if !self.extra.is_empty() {
            data.push_str(&self.extra.join("\r\n"));
            data.push_str("\r\n");
        }
        self.ini_rev = Some(write(&dir.join("LayoutFlag.ini"), self.ini_rev, data)?);
        Ok(())
    }
}
#[cfg(feature = "words")]
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
#[cfg(feature = "words")]
pub const SEPARATORS: &str = " .,!?;:…()[]{}\"«»";
#[cfg(feature = "words")]
pub fn replacement<'a>(
    prefix: &'a str,
    map: &HashMap<String, String>,
) -> Option<(&'a str, String)> {
    let trimmed = prefix.trim_end_matches(|c| SEPARATORS.contains(c));
    if trimmed.len() == prefix.len() {
        return None;
    }
    let before = trimmed.trim_end_matches(is_word);
    let key = &trimmed[before.len()..];
    let value = map.get(&key.to_lowercase())?;
    Some((before, format!("{value}{}", &prefix[trimmed.len()..])))
}
#[cfg(all(test, feature = "words"))]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn duplicate_json() {
        for bad in [
            r#"{"a":"1","a":"2"}"#,
            r#"{"a":"1","\u0061":"2"}"#,
            "{}{}",
            "[]",
        ] {
            assert!(parse_words(bad).is_err());
        }
    }
    #[test]
    fn dictionary() {
        let mut s = Settings::default();
        s.set_words(serde_json::from_str(include_str!("../default.json")).unwrap())
            .unwrap();
        assert_eq!(s.words.len(), 6);
        for (k, v) in s.words.iter() {
            let text = format!("я {k}, ");
            assert_eq!(
                replacement(&text, &s.lookup),
                Some(("я ", format!("{}, ", v.as_str().unwrap())))
            );
        }
        assert_eq!(
            replacement("срфеПЗЕ ", &s.lookup),
            Some(("", "chatGPT ".into()))
        );
        for t in ["вшысщкв", "1вшысщкв ", "вшысщкв_ ", "?"] {
            assert!(replacement(t, &s.lookup).is_none())
        }
    }
    #[test]
    fn roundtrip() {
        let d = std::env::current_dir()
            .unwrap()
            .join(format!("target/test-data-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("LayoutFlag.ini"),"Gap=20\nSound=True\nMode=3\nGame=True\nGames=a|b\nApps=f|g\nReplace=True\n[Words]\nя=тест").unwrap();
        let _ = fs::remove_file(d.join("Words.json"));
        let mut s = Settings::start(&d).unwrap();
        assert_eq!(s.lookup["я"], "тест");
        s.save(&d).unwrap();
        assert_eq!(s, Settings::load(&d).unwrap());
        fs::write(d.join("Words.json"), "{").unwrap();
        assert!(Settings::load(&d).unwrap().require_words().is_err());
        fs::remove_dir_all(d).unwrap();
    }
}
