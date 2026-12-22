#[cfg(feature = "words")]
use serde_json::{Map, Value};
#[cfg(feature = "words")]
use std::{collections::HashMap, sync::Arc};
use std::{
    fs, io,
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
    pub mode: usize,
    pub enabled: bool,
    pub sound: bool,
    pub volume: u8,
    pub tone: String,
    pub flip: bool,
    pub gap: i32,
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
impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: 0,
            enabled: true,
            sound: false,
            volume: 45,
            tone: String::new(),
            flip: true,
            gap: 12,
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
fn text(file: &Path) -> io::Result<String> {
    Ok(fs::read_to_string(file)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}
fn write(path: &Path, data: String) -> io::Result<()> {
    let tmp = path.with_extension("rust.tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)
}
impl Settings {
    pub fn load(dir: &Path) -> io::Result<Self> {
        let mut s = Self::default();
        #[cfg(feature = "words")]
        let mut legacy = None;
        #[cfg(not(feature = "words"))]
        let mut preserve = false;
        let ini = dir.join("LayoutFlag.ini");
        if ini.try_exists()? {
            for line in text(&ini)?.lines() {
                #[cfg(not(feature = "words"))]
                if preserve || line == "[Words]" {
                    preserve = true;
                    s.extra.push(line.into());
                    continue;
                }
                #[cfg(feature = "words")]
                if line == "[Words]" {
                    legacy = Some(Map::new());
                    continue;
                }
                let Some((k, v)) = line.split_once('=') else {
                    continue;
                };
                #[cfg(feature = "words")]
                if let Some(ref mut m) = legacy {
                    m.insert(k.trim().to_owned(), Value::String(v.trim().to_owned()));
                    continue;
                }
                let yes = v.eq_ignore_ascii_case("true");
                match k {
                    "Mode" => s.mode = v.parse().unwrap_or(0).min(3),
                    "Enabled" => s.enabled = yes,
                    "Game" => s.game = yes,
                    "Games" => s.games = paths(v),
                    "Flip" => s.flip = yes,
                    "Sound" => s.sound = yes,
                    "Tone" => s.tone = v.into(),
                    "Volume" => s.volume = v.parse().unwrap_or(45).min(100),
                    "Gap" => s.gap = v.parse().unwrap_or(12).clamp(0, 120),
                    "Replace" => s.replace = yes,
                    "Apps" => s.apps = paths(v),
                    _ => s.extra.push(line.into()),
                }
            }
        }
        #[cfg(feature = "words")]
        {
            let file = dir.join("Words.json");
            let new = !file.try_exists()?;
            let words = if !new {
                serde_json::from_str(&text(&file)?)
                    .map_err(|e| error(format!("Words.json: {e}")))?
            } else {
                legacy.unwrap_or_else(|| {
                    serde_json::from_str(include_str!("../default.json")).unwrap()
                })
            };
            s.set_words(words)?;
            if new {
                s.save_words(dir)?;
            }
        }
        if !ini.try_exists()? {
            s.save(dir)?;
        }
        Ok(s)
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
                return Err(error(format!("Проверьте запись: {k}")));
            }
            if lookup.insert(k.to_lowercase(), val.to_owned()).is_some() {
                return Err(error(format!("Повтор слова: {k}")));
            }
        }
        self.lookup = Arc::new(lookup);
        self.words = Arc::new(words);
        Ok(())
    }
    #[cfg(feature = "words")]
    pub fn save_words(&self, dir: &Path) -> io::Result<()> {
        write(
            &dir.join("Words.json"),
            serde_json::to_string_pretty(&*self.words)? + "\n",
        )
    }
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        let b = |x: bool| if x { "True" } else { "False" };
        write(&dir.join("LayoutFlag.ini"),format!("Mode={}\r\nGame={}\r\nGames={}\r\nVolume={}\r\nFlip={}\r\nTone={}\r\nSound={}\r\nEnabled={}\r\nReplace={}\r\nGap={}\r\nApps={}\r\n{}",self.mode,b(self.game),self.games.join("|"),self.volume,b(self.flip),self.tone,b(self.sound),b(self.enabled),b(self.replace),self.gap,self.apps.join("|"),self.extra.join("\r\n")))
    }
}
#[cfg(feature = "words")]
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
#[cfg(feature = "words")]
pub fn replacement<'a>(
    prefix: &'a str,
    map: &HashMap<String, String>,
) -> Option<(&'a str, String)> {
    let trimmed = prefix.trim_end_matches(|c| " .,!?;:…()[]{}\"«»".contains(c));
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
        let d = std::env::current_dir().unwrap().join("target/test-data");
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("LayoutFlag.ini"),"Gap=20\nSound=True\nMode=3\nGame=True\nGames=a|b\nApps=f|g\nReplace=True\n[Words]\nя=тест").unwrap();
        let _ = fs::remove_file(d.join("Words.json"));
        let s = Settings::load(&d).unwrap();
        assert_eq!(s.lookup["я"], "тест");
        s.save(&d).unwrap();
        assert_eq!(s, Settings::load(&d).unwrap());
        fs::write(d.join("Words.json"), "{").unwrap();
        assert!(Settings::load(&d).is_err());
    }
}
