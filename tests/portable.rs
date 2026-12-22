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
fn sound_compatibility() {
    let d = Copy::new("legacy-sound");
    for (extra, auto, tone) in [
        ("", 27, ""),
        ("AutoVolume=0\nAutoTone=second.wav", 0, "second.wav"),
    ] {
        fs::write(
            d.0.join("LayoutFlag.ini"),
            format!("Volume=27\nTone=first.wav\n{extra}"),
        )
        .unwrap();
        d.run(&["enable", "off"], "", true);
        let out = d.ini();
        for expected in [
            "Volume=27".into(),
            "Tone=first.wav".into(),
            format!("AutoVolume={auto}"),
            format!("AutoTone={tone}"),
        ] {
            assert!(out.lines().any(|line| line == expected));
        }
        assert!(!d.0.join("Words.json").exists());
    }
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
    for line in [
        "Replace=True",
        "Gap=20",
        "Mode=1",
        "; note",
        "Custom=ok",
        "Opacity=100",
    ] {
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
fn sound_and_opacity() {
    let d = Copy::new("flags");
    for (v, ok) in [("14", false), ("15", true), ("100", true), ("101", false)] {
        d.run(&["opacity", v], "", ok);
        if ok {
            assert!(d.ini().contains(&format!("Opacity={v}")))
        }
    }
    d.run(&["auto-tone", "system"], "", false);
    for (a, b) in [("100", "0"), ("0", "100")] {
        d.run(&["volume", a], "", true);
        d.run(&["auto-volume", b], "", true);
        let ini = d.ini();
        assert!(ini.lines().any(|l| l == format!("Volume={a}")));
        assert!(ini.lines().any(|l| l == format!("AutoVolume={b}")));
    }
    assert_eq!(d.0.join("Words.json").exists(), cfg!(feature = "words"));
}
