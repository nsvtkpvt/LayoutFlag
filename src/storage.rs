use std::{
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::Path,
    time::{Duration, Instant},
};

pub fn lock(dir: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".LayoutFlag.lock"))?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_millis(500) => {
                std::thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(e.into()),
        }
    }
}
pub fn fingerprint(data: &str) -> u64 {
    let mut h = DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}
#[test]
fn stale_write() {
    let d = std::path::PathBuf::from("target").join(format!("conflict-{}", std::process::id()));
    fs::create_dir(&d).unwrap();
    let path = d.join("sample.ini");
    let g = lock(&d).unwrap();
    let rev = write(&path, None, "first".into()).unwrap();
    fs::write(&path, "other").unwrap();
    assert!(write(&path, Some(rev), "mine".into()).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "other");
    assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
    drop(g);
    fs::remove_dir_all(d).unwrap();
}
pub fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
// The caller holds the directory lock. Recheck the snapshot after flushing the temporary file.
pub fn write(path: &Path, expected: Option<u64>, data: String) -> io::Result<u64> {
    use std::{
        io::Write,
        sync::atomic::{AtomicUsize, Ordering},
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let tmp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut f = File::create_new(&tmp)?;
    let result = (|| {
        f.write_all(data.as_bytes())?;
        f.sync_all()?;
        drop(f);
        let replace = || {
            if read(path)?.as_deref().map(fingerprint) != expected {
                return Err(io::Error::other(
                    "Файл изменён. Перечитайте данные перед сохранением",
                ));
            }
            fs::rename(&tmp, path)
        };
        for attempt in 1..=5 {
            match replace() {
                Ok(()) => break,
                Err(e) if attempt < 5 && matches!(e.raw_os_error(), Some(5 | 32)) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(e) => return Err(e),
            }
        }
        Ok(fingerprint(&data))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
