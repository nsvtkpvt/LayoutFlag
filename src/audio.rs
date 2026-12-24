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
fn scale(wav: &mut [u8], volume: u8) -> Option<()> {
    if wav.get(..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut pos = 12;
    let mut width = 0;
    while pos + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().ok()?) as usize;
        let start = pos + 8;
        let end = start + size;
        if end > wav.len() {
            return None;
        }
        match &wav[pos..pos + 4] {
            b"fmt " if size >= 16 => {
                let f = &wav[start..end];
                if f[..2] != [1, 0]
                    && !(f[..2] == [254, 255] && size >= 40 && f[24..28] == [1, 0, 0, 0])
                {
                    return None;
                }
                let bits = u16::from_le_bytes([f[14], f[15]]);
                if !matches!(bits, 8 | 16 | 24 | 32) {
                    return None;
                }
                width = bits as usize / 8;
            }
            b"data" if width != 0 && size >= width => {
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
                return Some(());
            }
            _ => {}
        }
        pos = end + (size & 1);
    }
    None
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
    if speed == 100
        || wav.len() < 44
        || &wav[12..24] != b"fmt \x10\0\0\0\x01\0\x01\0"
        || &wav[32..40] != b"\x02\0\x10\0data"
        || !wav.len().is_multiple_of(2)
        || u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize != wav.len() - 44
    {
        return;
    }
    let rate = u32::from_le_bytes(wav[24..28].try_into().unwrap()) as usize;
    let count = (wav.len() - 44) / 2;
    if !(8000..=48000).contains(&rate) || !(rate / 10..=rate * 3).contains(&count) {
        return;
    }
    let x: Vec<f32> = wav[44..]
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
        for j in center.saturating_sub(radius)..=(center + radius).min(count - size) {
            let (mut energy, mut cross) = (1.0, 0.0);
            for k in (0..n).step_by((rate / 6000).max(1)) {
                let a = y[pos + k];
                let b = x[j + k];
                energy += a * a + b * b;
                cross += a * b;
            }
            let score =
                2. * cross / energy - 0.04 * (j.abs_diff(center) as f32 / radius as f32).powi(2);
            if score > best {
                best = score;
                src = j;
            }
        }
        for k in 0..n {
            let t = k as f32 / n as f32;
            y[pos + k] += t * t * (3. - 2. * t) * (x[src + k] - y[pos + k]);
        }
        y[pos + n..pos + size].copy_from_slice(&x[src + n..src + size]);
    }
    wav.truncate(44);
    wav.reserve(len * 2);
    for v in y {
        wav.extend_from_slice(&(v.round() as i16).to_le_bytes());
    }
    wav[4..8].copy_from_slice(&((36 + len * 2) as u32).to_le_bytes());
    wav[40..44].copy_from_slice(&((len * 2) as u32).to_le_bytes());
}
struct Voice {
    stamp: (std::time::SystemTime, u64, u8, u8),
    bytes: Vec<u8>,
}
#[derive(Default)]
pub struct Player {
    voices: [Option<Voice>; 2],
    mixer: Option<MixerSession>,
    cache: Option<(String, u8, Vec<u8>)>,
}
impl Player {
    pub fn mixer(&mut self, active: bool) {
        if !active {
            self.mixer = None;
        } else if self.mixer.is_none() {
            self.mixer = MixerSession::open();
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
        let (index, file) = match lang {
            "ru" => (0, "ru.wav"),
            "en" => (1, "en.wav"),
            _ => return Err(error("Нет голосовой записи")),
        };
        self.stop();
        let meta = fs::metadata(dir.join("Sounds").join(file))?;
        if s.volume == 0 {
            return Ok(());
        }
        let stamp = (meta.modified()?, meta.len(), s.volume, s.voice_speed);
        let slot = &mut self.voices[index];
        if !slot.as_ref().is_some_and(|v| v.stamp == stamp) {
            let mut bytes = load(dir, file, s.volume)?;
            tempo(&mut bytes, s.voice_speed);
            *slot = Some(Voice { stamp, bytes });
        }
        Self::output(&slot.as_ref().unwrap().bytes, preview)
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
