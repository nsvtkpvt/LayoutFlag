use crate::config::*;
use std::{
    fs, io,
    path::{Component, Path},
    ptr::null_mut,
};
use windows_sys::Win32::Media::Audio::*;

fn soft() -> Vec<u8> {
    let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    for v in [22050u32, 44100] {
        wav.extend(v.to_le_bytes());
    }
    wav.extend(b"\x02\0\x10\0data");
    wav.extend(22050u32.to_le_bytes());
    for i in 0..11025 {
        use std::f64::consts::PI;
        let t = i as f64 / 22050.;
        let hz = 392.;
        let a = (t / 0.042).min(1.);
        let b = ((t - 0.042) / 0.458).max(0.);
        let env = 0.5 * (1. - (PI * a).cos()) * (PI * b / 2.).cos().powi(4);
        wav.extend(((4600. * env * (2. * PI * hz * t).sin()) as i16).to_le_bytes());
    }
    let size = (wav.len() - 8) as u32;
    wav[4..8].copy_from_slice(&size.to_le_bytes());
    wav
}
struct Pcm {
    data: std::ops::Range<usize>,
    width: usize,
    channels: usize,
    rate: usize,
}
fn pcm(wav: &[u8]) -> Option<Pcm> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let limit = (u32::from_le_bytes(wav[4..8].try_into().ok()?) as usize).checked_add(8)?;
    let wav = wav.get(..limit)?;
    let mut pos = 12usize;
    let mut format = None;
    let mut data = None;
    while pos < limit {
        if limit - pos < 8 {
            return None;
        }
        let size = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().ok()?) as usize;
        let start = pos + 8;
        let end = start.checked_add(size)?;
        if end > wav.len() {
            return None;
        }
        match &wav[pos..pos + 4] {
            b"fmt " => {
                if format.is_some() || size < 16 || size == 17 {
                    return None;
                }
                let f = &wav[start..end];
                let extra = if size >= 18 {
                    u16::from_le_bytes([f[16], f[17]]) as usize
                } else {
                    0
                };
                if 18 + extra > size && size != 16 {
                    return None;
                }
                if f[..2] != [1, 0]
                    && !(f[..2] == [254, 255]
                        && extra >= 22
                        && f[24..40] == [1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113])
                {
                    return None;
                }
                let bits = u16::from_le_bytes([f[14], f[15]]);
                if !matches!(bits, 8 | 16 | 24 | 32) {
                    return None;
                }
                let width = bits as usize / 8;
                let channels = u16::from_le_bytes([f[2], f[3]]) as usize;
                let rate = u32::from_le_bytes(f[4..8].try_into().ok()?);
                let align = u16::from_le_bytes([f[12], f[13]]);
                if rate == 0
                    || channels == 0
                    || align as usize != channels * width
                    || rate.checked_mul(align as u32)?
                        != u32::from_le_bytes(f[8..12].try_into().ok()?)
                {
                    return None;
                }
                format = Some((width, channels, rate as usize));
            }
            b"data" if format.is_none() || data.is_some() => return None,
            b"data" => data = Some(start..end),
            _ => {}
        }
        pos = if end == limit {
            end
        } else {
            end.checked_add(size & 1)?
        };
    }
    let (width, channels, rate) = format?;
    let data = data?;
    if data.is_empty() || !data.len().is_multiple_of(width * channels) {
        return None;
    }
    Some(Pcm {
        data,
        width,
        channels,
        rate,
    })
}
fn scale(wav: &mut [u8], volume: u8) -> Option<()> {
    let Pcm { width, data, .. } = pcm(wav)?;
    let (start, end) = (data.start, data.end);
    if volume == 100 {
        return Some(());
    }
    if width == 2 {
        for sample in wav[start..end].as_chunks_mut::<2>().0 {
            let value = i16::from_le_bytes(*sample) as i32;
            *sample = ((value * i32::from(volume) / 100) as i16).to_le_bytes();
        }
        return Some(());
    }
    for sample in wav[start..end].chunks_exact_mut(width) {
        if width == 1 {
            sample[0] = (128 + (sample[0] as i32 - 128) * volume as i32 / 100) as u8;
            continue;
        }
        let mut n = if sample[width - 1] & 128 != 0 {
            -1i64
        } else {
            0
        };
        for &c in sample.iter().rev() {
            n = (n << 8) | c as i64;
        }
        sample.copy_from_slice(&(n * volume as i64 / 100).to_le_bytes()[..width]);
    }
    Some(())
}
fn load(dir: &Path, tone: &str, volume: u8) -> io::Result<Vec<u8>> {
    let mut wav = if tone.is_empty() {
        soft()
    } else {
        let file = if tone == "@system" {
            reg_get(
                r"AppEvents\Schemes\Apps\.Default\SystemAsterisk\.Current",
                "",
            )
            .ok_or_else(|| error("Нет системного звука"))?
            .into()
        } else {
            let p = Path::new(tone);
            if !matches!(p.components().next(), Some(Component::Normal(_)))
                || p.components().count() != 1
                || !tone.to_lowercase().ends_with(".wav")
            {
                return Err(error("Требуется файл WAV"));
            }
            dir.join("Sounds").join(p)
        };
        if fs::metadata(&file)?.len() > 10 * 1024 * 1024 {
            return Err(error("Максимум 10 МБ"));
        }
        fs::read(file)?
    };
    scale(&mut wav, volume).ok_or_else(|| error("Нужен WAV PCM 8, 16, 24 или 32 бит"))?;
    Ok(wav)
}
// Keep the default process session shared with PlaySound alive between cues.
// No buffers are submitted to this handle; Windows owns the mixer level.
struct MixerSession(HWAVEOUT);
impl MixerSession {
    fn open() -> Option<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: 24000,
            nAvgBytesPerSec: 48000,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut handle = null_mut();
        let result = unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) };
        (result == 0).then(|| Self(handle))
    }
}
impl Drop for MixerSession {
    fn drop(&mut self) {
        unsafe {
            waveOutClose(self.0);
        }
    }
}
// Short mono PCM cues: overlap similar waveform segments at their native
// sample rate. Bound the work on the event thread and leave other WAVs intact.
fn tempo(wav: &mut Vec<u8>, speed: u8) {
    if speed == 100 || !(50..=200).contains(&speed) {
        return;
    }
    let Some(Pcm {
        data,
        width: 2,
        channels: 1,
        rate,
    }) = pcm(wav)
    else {
        return;
    };
    let count = data.len() / 2;
    if !(8000..=48000).contains(&rate) || !(rate / 10..=rate * 3).contains(&count) {
        return;
    }
    let x: Vec<f32> = wav[data]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| i16::from_le_bytes([p[0], p[1]]) as f32)
        .collect();
    let speed = usize::from(speed);
    let len = (count * 100 + speed / 2) / speed;
    let hop = rate / 50;
    let overlap = hop * 3 / 4;
    let radius = hop / 3;
    let mut y = vec![0.0; len];
    y[..hop + overlap].copy_from_slice(&x[..hop + overlap]);
    for pos in (hop..len).step_by(hop) {
        let size = (len - pos).min(hop + overlap);
        let n = overlap.min(size);
        let center = (pos * speed / 100).min(count - size);
        let mut best = f32::NEG_INFINITY;
        let mut src = center;
        // Evaluate eight adjacent candidates together, keeping summation
        // order and the full set of offsets unchanged for each candidate.
        let last = (center + radius).min(count - size);
        for base in (center.saturating_sub(radius)..=last).step_by(8) {
            let lanes = (last - base + 1).min(8);
            let mut energies = [1.0; 8];
            let mut crosses = [0.0; 8];
            let offset = (base + 8).saturating_sub(count - n + 1);
            for k in (0..n).step_by((rate / 6000).max(1)) {
                let a = y[pos + k];
                let chunk = &x[base - offset + k..][..8];
                for i in 0..8 {
                    let b = chunk[i];
                    energies[i] += a * a + b * b;
                    crosses[i] += a * b;
                }
            }
            for lane in 0..lanes {
                let j = base + lane;
                let (energy, cross) = (energies[lane + offset], crosses[lane + offset]);
                let score = 2. * cross / energy
                    - 0.04 * (j.abs_diff(center) as f32 / radius as f32).powi(2);
                if score > best {
                    best = score;
                    src = j;
                }
            }
        }
        for k in 0..n {
            let t = k as f32 / n as f32;
            y[pos + k] += t * t * (3. - 2. * t) * (x[src + k] - y[pos + k]);
        }
        y[pos + n..pos + size].copy_from_slice(&x[src + n..src + size]);
    }
    wav.clear();
    wav.extend_from_slice(b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
    wav.extend((rate as u32).to_le_bytes());
    wav.extend((rate as u32 * 2).to_le_bytes());
    wav.extend_from_slice(b"\x02\0\x10\0data\0\0\0\0");
    wav.reserve(len * 2);
    for v in y {
        wav.extend_from_slice(&(v.round() as i16).to_le_bytes());
    }
    wav[4..8].copy_from_slice(&((36 + len * 2) as u32).to_le_bytes());
    wav[40..44].copy_from_slice(&((len * 2) as u32).to_le_bytes());
}
struct Voice {
    stamp: (std::time::SystemTime, u64),
    speed: u8,
    volume: u8,
    original: Vec<u8>,
    bytes: Vec<u8>,
}
const SLOTS: usize = 4;
fn language_file(lang: &str) -> io::Result<String> {
    if !(2..=3).contains(&lang.len())
        || !lang.bytes().all(|c| c.is_ascii_alphabetic())
        || matches!(
            lang.to_ascii_lowercase().as_str(),
            "con" | "prn" | "aux" | "nul"
        )
    {
        return Err(error("Недопустимый код языка"));
    }
    Ok(format!("{}.wav", lang.to_ascii_lowercase()))
}
fn stamp(dir: &Path, file: &str) -> io::Result<(std::time::SystemTime, u64)> {
    let m = dir.join("Sounds").join(file).metadata()?;
    Ok((m.modified()?, m.len()))
}
#[derive(Default)]
pub struct Player {
    files: [String; SLOTS],
    voices: [Option<Voice>; SLOTS],
    checked: [Option<std::time::Instant>; SLOTS],
    next: usize,
    mixer: Option<MixerSession>,
    failed_open: Option<std::time::Instant>,
    cache: Option<(String, u8, Vec<u8>)>,
}
impl Player {
    pub fn reload(&mut self, dir: &Path) {
        self.stop();
        self.cache = None;
        self.checked = [None; SLOTS];
        for (slot, file) in self.voices.iter_mut().zip(&self.files) {
            if slot
                .as_ref()
                .is_some_and(|v| Some(v.stamp) != stamp(dir, file).ok())
            {
                *slot = None;
            }
        }
    }
    pub fn mixer(&mut self, active: bool) {
        if !active {
            self.mixer = None;
            self.failed_open = None;
        } else if self.mixer.is_none()
            && self.failed_open.is_none_or(|t| t.elapsed().as_secs() >= 5)
        {
            self.mixer = MixerSession::open();
            self.failed_open = self.mixer.is_none().then(std::time::Instant::now);
        }
    }
    pub fn language(&mut self, dir: &Path, s: &Settings, lang: &str) -> io::Result<()> {
        if self.voice(dir, s, lang, false).is_ok() {
            return Ok(());
        }
        self.play(dir, s, false)
    }
    #[cfg(not(feature = "gui"))]
    pub fn preview_voice(&mut self, dir: &Path, s: &Settings, lang: &str) -> io::Result<()> {
        self.voice(dir, s, lang, true)
    }
    fn voice(&mut self, dir: &Path, s: &Settings, lang: &str, preview: bool) -> io::Result<()> {
        self.stop();
        if s.volume == 0 {
            return Ok(());
        }
        let index = self.slot(lang)?;
        Self::output(self.prepare(dir, s, index)?, preview)
    }
    fn slot(&mut self, lang: &str) -> io::Result<usize> {
        if let Some(i) = self.files.iter().position(|f| {
            f.strip_suffix(".wav")
                .is_some_and(|stem| stem.eq_ignore_ascii_case(lang))
        }) {
            return Ok(i);
        }
        let file = language_file(lang)?;
        let i = self.next;
        self.next = (i + 1) % SLOTS;
        self.files[i] = file;
        self.checked[i] = None;
        self.voices[i] = None;
        Ok(i)
    }
    fn prepare(&mut self, dir: &Path, s: &Settings, index: usize) -> io::Result<&[u8]> {
        let file = &self.files[index];
        let slot = &mut self.voices[index];
        if self.checked[index].is_none_or(|t| t.elapsed().as_secs() >= 2)
            || slot.as_ref().is_some_and(|v| v.speed != s.voice_speed)
        {
            self.checked[index] = Some(std::time::Instant::now());
            let current = stamp(dir, file);
            if !slot.as_ref().is_some_and(|v| {
                Some(&v.stamp) == current.as_ref().ok() && v.speed == s.voice_speed
            }) {
                *slot = None;
                let stamp = current?;
                let mut original = load(dir, file, 100)?;
                tempo(&mut original, s.voice_speed);
                *slot = Some(Voice {
                    stamp,
                    speed: s.voice_speed,
                    volume: 0,
                    original,
                    bytes: Vec::new(),
                });
            }
        }
        let v = slot.as_mut().ok_or_else(|| error("Нет голосовой записи"))?;
        if s.volume == 100 {
            return Ok(&v.original);
        }
        if v.volume != s.volume {
            v.bytes.clone_from(&v.original);
            scale(&mut v.bytes, s.volume).ok_or_else(|| error("Некорректный голосовой WAV"))?;
            v.volume = s.volume;
        }
        Ok(&v.bytes)
    }
    pub fn stop(&self) {
        if self.cache.is_some() || self.voices.iter().any(Option::is_some) {
            unsafe {
                PlaySoundW(std::ptr::null(), null_mut(), 0);
            }
        }
    }
    pub fn play(&mut self, dir: &Path, s: &Settings, refresh: bool) -> io::Result<()> {
        self.play_tone(dir, &s.tone, s.volume, refresh)
    }
    fn play_tone(&mut self, dir: &Path, key: &str, volume: u8, refresh: bool) -> io::Result<()> {
        self.stop();
        if volume == 0 {
            return Ok(());
        }
        let cache = &mut self.cache;
        if refresh
            || !cache
                .as_ref()
                .is_some_and(|(tone, vol, _)| tone == key && *vol == volume)
        {
            *cache = Some((key.to_owned(), volume, load(dir, key, volume)?));
        }
        // Keep the buffer owned until playback has stopped, including on exit.
        let bytes = &cache.as_ref().unwrap().2;
        Self::output(bytes, refresh)
    }
    fn output(bytes: &[u8], refresh: bool) -> io::Result<()> {
        if unsafe {
            PlaySoundW(
                bytes.as_ptr().cast(),
                null_mut(),
                SND_MEMORY
                    | (if cfg!(feature = "gui") || !refresh {
                        SND_ASYNC
                    } else {
                        SND_SYNC
                    })
                    | SND_NODEFAULT,
            )
        } == 0
        {
            return Err(error("Не удалось воспроизвести звук"));
        }
        Ok(())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}
#[test]
fn language_slots() {
    let mut p = Player::default();
    for bad in [
        "", "a", "../", "a.b", "a/b", "a\\b", "con", "NUL", "123", "enUS", "ру",
    ] {
        assert!(p.slot(bad).is_err());
    }
    for lang in ["ru", "en", "de", "uk", "fra"] {
        p.slot(lang).unwrap();
    }
    assert_eq!(p.files, ["fra.wav", "en.wav", "de.wav", "uk.wav"]);
    assert_eq!(p.slot("DE").unwrap(), 2);
}
#[test]
fn reload_preserves_voice_and_session() {
    let dir = std::path::PathBuf::from(format!("target/voice-cache-{}", std::process::id()));
    fs::create_dir_all(dir.join("Sounds")).unwrap();
    let file = dir.join("Sounds/ru.wav");
    let mut p = Player::default();
    assert_eq!(p.slot("ru").unwrap(), 0);
    let mut s = Settings::default();
    s.voice_speed = 110;
    assert!(p.prepare(&dir, &s, 0).is_err());
    fs::write(&file, soft()).unwrap();
    assert!(p.prepare(&dir, &s, 0).is_err());
    p.mixer(true);
    let handle = p.mixer.as_ref().map(|m| m.0);
    p.reload(&dir);
    let a = p.prepare(&dir, &s, 0).unwrap().to_vec();
    let ptr = p.voices[0].as_ref().unwrap().original.as_ptr();
    s.volume = 5;
    s.gap = 7;
    p.reload(&dir);
    assert_ne!(a, p.prepare(&dir, &s, 0).unwrap());
    assert_eq!(ptr, p.voices[0].as_ref().unwrap().original.as_ptr());
    assert_eq!(handle, p.mixer.as_ref().map(|m| m.0));
    fs::write(&file, b"bad").unwrap();
    assert!(p.prepare(&dir, &s, 0).is_ok());
    p.reload(&dir);
    assert!(p.prepare(&dir, &s, 0).is_err());
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn riff_bounds_and_pcm_guid() {
    let mut w = soft();
    for at in [4, 16, 40] {
        let mut bad = w.clone();
        bad[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(pcm(&bad).is_none());
    }
    w[16] = 40;
    w[20] = 254;
    w[21] = 255;
    w.splice(
        36..36,
        [
            22, 0, 16, 0, 4, 0, 0, 0, 1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
        ],
    );
    let len = w.len() as u32 - 8;
    w[4..8].copy_from_slice(&len.to_le_bytes());
    assert!(pcm(&w).is_some());
    w[59] ^= 1;
    assert!(pcm(&w).is_none());
}
#[test]
fn metadata_voice() {
    let mut w = soft();
    w.splice(12..12, *b"JUNK\x01\0\0\0x\0");
    w.extend_from_slice(b"LIST\x04\0\0\0INFO");
    let len = w.len() as u32 - 8;
    w[4..8].copy_from_slice(&len.to_le_bytes());
    tempo(&mut w, 110);
    let mut plain = soft();
    tempo(&mut plain, 110);
    assert_eq!(w, plain);
    assert!(w.len() < soft().len());
    for vol in [100, 5] {
        scale(&mut w, vol).unwrap();
        scale(&mut plain, vol).unwrap();
        assert_eq!(w, plain);
    }
}
#[test]
fn voice_duration_and_pitch() {
    let original = soft();
    for speed in [50, 75, 99, 100, 101, 133, 200] {
        let mut data = original.clone();
        tempo(&mut data, speed);
        if speed == 100 {
            assert_eq!(data, original);
        }
        let samples = (11025 * 100 + speed as usize / 2) / speed as usize;
        assert_eq!(data.len(), 44 + 2 * samples);
        assert_eq!(
            u32::from_le_bytes(data[40..44].try_into().unwrap()) as usize,
            2 * samples
        );
        let crossings = data[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        let n = crossings[..samples / 2]
            .windows(2)
            .filter(|p| p[0] <= 0 && p[1] > 0)
            .count();
        assert!((n as f64 * 44100. / samples as f64 - 392.).abs() < 18.);
    }
    let mut other = original.clone();
    other[22] = 2;
    let copy = other.clone();
    tempo(&mut other, 150);
    assert_eq!(other, copy);
}
#[test]
#[ignore = "manual local voice benchmark"]
fn profile_voice_speed() {
    let root = std::env::var_os("LAYOUTFLAG_VOICE_DIR").unwrap();
    for name in ["ru.wav", "en.wav"] {
        let data = load(Path::new(&root), name, 45).unwrap();
        for speed in [50, 75, 100, 125, 200] {
            let mut wav = data.clone();
            let start = std::time::Instant::now();
            tempo(&mut wav, speed);
            println!(
                "{name} {speed}% {} ms {:?}",
                (wav.len() - 44) / 48,
                start.elapsed()
            );
            assert_eq!(
                wav.len(),
                44 + 2 * (((data.len() - 44) / 2 * 100 + speed as usize / 2) / speed as usize)
            );
            assert!(scale(&mut wav, 100).is_some());
        }
    }
}
#[test]
fn file_limits() {
    let root = std::path::PathBuf::from(format!("target/wav-{}", std::process::id()));
    let sounds = root.join("Sounds");
    fs::create_dir_all(&sounds).unwrap();
    let file = sounds.join("sample.wav");
    fs::write(&file, soft()).unwrap();
    for vol in [0, 45, 100] {
        assert_eq!(
            load(&root, "sample.wav", vol).unwrap(),
            load(&root, "", vol).unwrap()
        );
    }
    assert!(load(&root, "../sample.wav", 100).is_err());
    fs::write(&file, b"RIFF").unwrap();
    assert!(load(&root, "sample.wav", 100).is_err());
    fs::write(&file, soft()).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(10 * 1024 * 1024 + 1)
        .unwrap();
    assert!(load(&root, "sample.wav", 45).is_err());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn scale_pcm16() {
    let mut wav = soft();
    for volume in [0, 1, 45, 99, 100] {
        for sample in [i16::MIN, -32767, -101, -1, 0, 1, 101, i16::MAX] {
            wav[44..46].copy_from_slice(&sample.to_le_bytes());
            scale(&mut wav, volume).unwrap();
            assert_eq!(
                i16::from_le_bytes([wav[44], wav[45]]) as i64,
                i64::from(sample) * i64::from(volume) / 100
            );
        }
    }
}
#[test]
#[ignore = "manual profile comparison"]
fn profile_media_wav() {
    let mut source = soft();
    source.resize(8 * 1024 * 1024 + 44, 73);
    source[4..8].copy_from_slice(&(8 * 1024 * 1024 + 36u32).to_le_bytes());
    source[40..44].copy_from_slice(&(8 * 1024 * 1024u32).to_le_bytes());
    let mut data = source.clone();
    for volume in [45, 100] {
        let mut times = Vec::new();
        for i in 0..=200 {
            data.copy_from_slice(&source);
            let start = std::time::Instant::now();
            scale(&mut data, std::hint::black_box(volume)).unwrap();
            std::hint::black_box(&data);
            if i > 0 {
                times.push(start.elapsed().as_nanos())
            }
        }
        times.sort_unstable();
        println!(
            "WAV {volume}% ns min={} median={} p95={} max={}",
            times[0], times[99], times[189], times[199]
        );
    }
}
#[test]
fn audio() {
    let mut data = soft();
    assert_eq!(data.len(), 22094);
    let original = data.clone();
    scale(&mut data, 100).unwrap();
    assert_eq!(data, original);
    scale(&mut data, 0).unwrap();
    assert!(data[44..].iter().all(|b| *b == 0));
    assert!(scale(&mut data[..90], 50).is_none());
    assert!(scale(&mut data[..90], 100).is_none());
    data[20] = 3;
    assert!(scale(&mut data, 100).is_none());
}
