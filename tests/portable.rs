#![cfg(not(feature = "gui"))]
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Child, Command, Stdio},
};
struct Copy(PathBuf);
impl Copy {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from("target").join(format!("portable-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::copy(env!("CARGO_BIN_EXE_LayoutFlag"), dir.join("test.exe")).unwrap();
        Self(dir)
    }
    fn spawn(&self, args: &[&str]) -> Child {
        Command::new(self.0.join("test.exe"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }
    fn run(&self, args: &[&str], input: &str, ok: bool) {
        let mut p = self.spawn(args);
        p.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = p.wait_with_output().unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn ini(&self) -> String {
        fs::read_to_string(self.0.join("LayoutFlag.ini")).unwrap()
    }
}
impl Drop for Copy {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
#[test]
fn menu_navigation() {
    let d = Copy::new("menu");
    let mut keys = String::from("99\n2\n");
    #[cfg(feature = "flags")]
    keys.push_str("3\n2\n121\n2\n36\n9\n35\n10\n65\n11\n85\n0\n");
    #[cfg(feature = "words")]
    keys.push_str(if cfg!(feature = "flags") {
        "4\n"
    } else {
        "3\n"
    });
    #[cfg(feature = "words")]
    keys.push_str("4\nTestMenu\nпервый текст\n4\nTestMenu\nвторой текст\n6\nTestMenu\nнет\n0\n");
    keys.push_str(if cfg!(all(feature = "words", feature = "flags")) {
        "5\n"
    } else {
        "4\n"
    });
    keys.push_str("1\n0\n0\n");
    let mut child = d.spawn(&["menu"]);
    child
        .stdin
        .take()
        .unwrap()
        .write_all(keys.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success() && text.contains("Выберите номер"));
    assert_eq!(text.contains("Флаги и звук"), cfg!(feature = "flags"));
    assert_eq!(
        text.contains("Автозамена и словарь"),
        cfg!(feature = "words")
    );
    assert!(d.ini().contains("Enabled=False") && d.ini().contains("Game=True"));
    #[cfg(feature = "flags")]
    assert!(d.ini().contains("Gap=36") && text.contains("Недопустимое число"));
    #[cfg(feature = "flags")]
    assert!(d.ini().contains("VoiceSpeed=85") && text.contains("Скорость голосов: 85%"));
    #[cfg(feature = "flags")]
    assert!(d.ini().contains("Transparency=35") && d.ini().contains("TrayTransparency=65"));
    #[cfg(feature = "words")]
    {
        let json = fs::read_to_string(d.0.join("Words.json")).unwrap();
        assert!(json.contains("первый текст") && !json.contains("второй текст"));
        assert!(text.contains("Ключ уже существует"));
    }
}
#[test]
fn transparency_limits() {
    let d = Copy::new("transparency");
    let path = d.0.join("LayoutFlag.ini");
    fs::write(&path, "Gap=19\nCustom=keep\n[Words]\nfoo=bar").unwrap();
    for key in ["opacity", "tray-opacity"] {
        let before = d.ini();
        for bad in ["-1", "91", "255", "abc"] {
            d.run(&[key, bad], "", false);
            assert_eq!(d.ini(), before);
        }
        d.run(&[key, "90"], "", cfg!(feature = "flags"));
    }
    #[cfg(feature = "flags")]
    {
        d.run(&["opacity", "0"], "", true);
        let data = d.ini();
        assert!(data.lines().any(|l| l == "Transparency=0"));
        assert!(
            data.contains("TrayTransparency=90")
                && data.contains("Custom=keep")
                && data.contains("foo=bar")
        );
        for key in ["Transparency", "TrayTransparency"] {
            let bad = format!("{key}=91");
            fs::write(&path, &bad).unwrap();
            d.run(&["enable", "off"], "", false);
            assert_eq!(d.ini(), bad);
        }
    }
}
#[test]
fn menu_eof_does_not_create_files() {
    let d = Copy::new("menu-eof");
    d.run(&["menu"], "", true);
    assert!(!d.0.join("LayoutFlag.ini").exists() && !d.0.join("Words.json").exists());
}
#[test]
fn invalid_ini_is_preserved() {
    let d = Copy::new("bad-ini");
    let path = d.0.join("LayoutFlag.ini");
    for bad in [
        "Game=maybe",
        "Enabled=",
        "Flip=2",
        "Sound=no",
        "Replace=on",
        "Mode=99",
        "Volume=400",
        "Volume=101",
        "Gap=-1",
        "Gap=121",
        "Gap=notnumber",
    ] {
        let data = format!("Custom=keep\r\n{bad}\r\n");
        fs::write(&path, &data).unwrap();
        let out = d.spawn(&["status"]).wait_with_output().unwrap();
        assert!(String::from_utf8_lossy(&out.stderr).contains(bad.split_once('=').unwrap().0));
        let out = d.spawn(&["reload"]).wait_with_output().unwrap();
        assert!(String::from_utf8_lossy(&out.stderr).contains(bad.split_once('=').unwrap().0));
        d.run(&["enable", "off"], "", false);
        assert_eq!(d.ini(), data);
    }
    fs::write(
        path,
        "Enabled=TrUe\nGame=false\nVolume=100\nMode=3\nGap=120\nCustom=keep",
    )
    .unwrap();
    d.run(&["game", "on"], "", true);
    assert!(d.ini().contains("Custom=keep"));
}
#[cfg(feature = "words")]
#[test]
fn one_json_prefix() {
    let d = Copy::new("json-status");
    for bad in ["{", r#"{"x":"a","X":"b"}"#] {
        fs::write(d.0.join("Words.json"), bad).unwrap();
        let out = d.spawn(&["status"]).wait_with_output().unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stderr)
                .matches("Words.json:")
                .count(),
            1
        );
    }
}
#[test]
fn sound_compatibility() {
    let d = Copy::new("legacy-sound");
    fs::write(
        d.0.join("LayoutFlag.ini"),
        "Volume=27\nTone=first.wav\nCustom=keep",
    )
    .unwrap();
    d.run(&["enable", "off"], "", true);
    let out = d.ini();
    for line in ["Volume=27", "Tone=first.wav", "Custom=keep"] {
        assert!(out.lines().any(|v| v == line));
    }
    assert!(!d.0.join("Words.json").exists());
}
#[cfg(feature = "words")]
#[test]
fn dictionary_presence() {
    for (ini, json) in [(false, false), (false, true), (true, false), (true, true)] {
        let d = Copy::new("presence");
        let file = d.0.join("Words.json");
        let custom = r#"{"test":"unique"}"#;
        if ini {
            fs::write(d.0.join("LayoutFlag.ini"), "").unwrap();
        }
        if json {
            fs::write(&file, custom).unwrap();
        }
        d.run(&["enable", "off"], "", true);
        assert_eq!(file.exists(), json || !ini);
        if json {
            assert_eq!(fs::read_to_string(&file).unwrap(), custom);
            for answer in ["", "\n", "нет\n"] {
                d.run(&["delete", "test"], answer, false);
                assert_eq!(fs::read_to_string(&file).unwrap(), custom);
            }
        }
    }
}
#[test]
fn ini() {
    let d = Copy::new("ini");
    let ini = d.0.join("LayoutFlag.ini");
    d.run(&["show"], "", false);
    assert!(!ini.exists());
    fs::write(&ini, "Replace=True \nGap=20 \nmode=1\n; note\nCustom=ok\n").unwrap();
    d.run(&["show"], "", true);
    d.run(&["enable", "off"], "", true);
    let out = d.ini();
    for line in ["Replace=True", "Gap=20", "Mode=1", "; note", "Custom=ok"] {
        assert!(out.lines().any(|v| v == line));
    }
    assert!(!d.0.join("Words.json").exists());
    fs::write(&ini, "Mode=1\nmode=0").unwrap();
    d.run(&["status"], "", true);
    d.run(&["game", "on"], "", false);
    assert_eq!(d.ini(), "Mode=1\nmode=0");
}
#[cfg(feature = "words")]
#[test]
fn first_config_before_start() {
    let d = Copy::new("first");
    d.run(&["search", "on"], "", true);
    d.run(&["replace", "on"], "", true);
    d.run(&["words"], "", true);
}
#[cfg(feature = "words")]
#[test]
fn words() {
    let d = Copy::new("words");
    let file = d.0.join("Words.json");
    fs::write(d.0.join("LayoutFlag.ini"), "Replace=True").unwrap();
    for args in [&["words"][..], &["put", "a", "b"], &["replace", "on"]] {
        d.run(args, "", false);
    }
    assert!(!file.exists());
    d.run(&["words", "init"], "", true);
    d.run(&["words", "init"], "", false);
    for bad in ["{", r#"{"a":"1","a":"2"}"#, r#"{"a":"1","A":"2"}"#] {
        fs::write(&file, bad).unwrap();
        d.run(&["words"], "", false);
        d.run(&["replace", "off"], "", true);
        assert_eq!(fs::read_to_string(&file).unwrap(), bad);
        assert!(d.ini().contains("Replace=False"));
    }
    fs::write(&file, r#"{"a":"one","b":"two","c":"three"}"#).unwrap();
    d.run(&["delete", "a"], "ДА\n", true);
    let before = fs::read(&file).unwrap();
    for input in ["", "\n", "нет\n"] {
        d.run(&["put", "B", "test"], input, false);
        assert_eq!(fs::read(&file).unwrap(), before);
    }
    d.run(&["put", "B", "a|b"], "ДА\n", true);
    let values: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(values["b"], "a|b");
    assert_eq!(
        values.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["b", "c"]
    );
    let workers = ["d", "e", "f", "g"].map(|key| d.spawn(&["put", key, "test"]));
    for w in workers {
        assert!(w.wait_with_output().unwrap().status.success())
    }
    let values: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    assert_eq!(values.as_object().unwrap().len(), 6);
}
#[cfg(feature = "flags")]
#[test]
fn sound_bounds() {
    let d = Copy::new("flags");
    for (v, ok) in [("0", true), ("100", true), ("101", false)] {
        d.run(&["volume", v], "", ok);
        if ok {
            assert!(d.ini().lines().any(|l| l == format!("Volume={v}")))
        }
    }
    assert_eq!(d.0.join("Words.json").exists(), cfg!(feature = "words"));
}
#[cfg(feature = "flags")]
#[test]
fn voice_speed_bounds() {
    let d = Copy::new("voice-speed");
    for speed in ["50", "75", "100", "133", "200"] {
        d.run(&["voice-speed", speed], "", true);
        assert!(d.ini().lines().any(|l| l == format!("VoiceSpeed={speed}")));
    }
    let saved = d.ini();
    for speed in ["49", "201", "-1", "abc"] {
        d.run(&["voice-speed", speed], "", false);
        assert_eq!(saved, d.ini());
    }
    d.run(&["play", "ru"], "", false);
    assert_eq!(saved, d.ini());
}
