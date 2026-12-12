//! What the system is playing, for the zen mode (M9): bands, beats and a
//! spectrum from the monitor of the default PipeWire/PulseAudio output.
//!
//! Sound is read through `pw-record` (or `parec`), only while zen is open. It
//! is analysed in memory and never stored.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use tokio::sync::watch;

pub const RATE: u32 = 48_000;
/// FFT size (about 43 ms of sound).
pub const N: usize = 2048;
/// New samples between two analyses (about 21 ms).
pub const HOP: usize = 1024;
/// Bars of the spectrum, 40 Hz to 12 kHz on a log scale.
pub const BARS: usize = 64;

const BASS: (f32, f32) = (20.0, 150.0);
const MID: (f32, f32) = (150.0, 2000.0);
const HIGH: (f32, f32) = (2000.0, 10_000.0);
/// A beat is at most this often.
const BEAT_GAP: Duration = Duration::from_millis(280);
/// Below this raw magnitude a band is silence, however its peak has decayed.
const FLOOR: f32 = 2e-4;

/// The sound right now; every value is 0..1.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AudioFrame {
    pub bass: f32,
    pub mid: f32,
    pub high: f32,
    /// Counts beats: a new value is a new beat.
    pub beats: u64,
    /// Strength of the last beat.
    pub beat: f32,
    pub spectrum: Vec<f32>,
    /// Where the sound comes from, or why there is none.
    pub source: String,
    pub error: Option<String>,
}

/// A band level normalized by its own slowly decaying peak.
#[derive(Debug, Clone, Copy)]
struct Band {
    peak: f32,
}

impl Band {
    fn norm(&mut self, raw: f32, dt: f32) -> f32 {
        // The peak halves in about three seconds of quieter sound.
        self.peak = raw.max(self.peak * 0.5f32.powf(dt / 3.0)).max(FLOOR);
        if raw <= FLOOR {
            0.0
        } else {
            (raw / self.peak).clamp(0.0, 1.0)
        }
    }
}

/// FFT, bands and beats over a stream of mono samples.
pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// The last `N` samples; `pos` is the oldest.
    ring: Vec<f32>,
    pos: usize,
    pending: usize,
    buf: Vec<Complex32>,
    bands: [Band; 3],
    spec_peak: Band,
    avg_bass: f32,
    prev_bass: f32,
    since_beat: Duration,
    frame: AudioFrame,
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let window = (0..N)
            .map(|i| {
                let x = std::f32::consts::TAU * i as f32 / (N - 1) as f32;
                0.5 - 0.5 * x.cos()
            })
            .collect();
        Analyzer {
            fft: FftPlanner::new().plan_fft_forward(N),
            window,
            ring: vec![0.0; N],
            pos: 0,
            pending: 0,
            buf: vec![Complex32::default(); N],
            bands: [Band { peak: FLOOR }; 3],
            spec_peak: Band { peak: FLOOR },
            avg_bass: 0.3,
            prev_bass: 0.0,
            since_beat: BEAT_GAP,
            frame: AudioFrame {
                spectrum: vec![0.0; BARS],
                ..AudioFrame::default()
            },
        }
    }

    pub fn frame(&self) -> &AudioFrame {
        &self.frame
    }

    /// Adds samples; returns true when a new analysis was made.
    pub fn push(&mut self, samples: &[f32]) -> bool {
        let mut analysed = false;
        for &s in samples {
            self.ring[self.pos] = if s.is_finite() { s } else { 0.0 };
            self.pos = (self.pos + 1) % N;
            self.pending += 1;
            if self.pending >= HOP {
                self.pending = 0;
                self.analyse();
                analysed = true;
            }
        }
        analysed
    }

    fn analyse(&mut self) {
        let dt = HOP as f32 / RATE as f32;
        let (new, old) = self.ring.split_at(self.pos);
        for (b, (s, w)) in self
            .buf
            .iter_mut()
            .zip(old.iter().chain(new).zip(&self.window))
        {
            *b = Complex32::new(s * w, 0.0);
        }
        self.fft.process(&mut self.buf);
        // Magnitudes of the first half, scaled so a full-scale sine is about 1.
        let scale = 4.0 / N as f32;
        let mag: Vec<f32> = self.buf[..N / 2].iter().map(|c| c.norm() * scale).collect();
        let hz = RATE as f32 / N as f32;
        let band = |(lo, hi): (f32, f32)| {
            let a = ((lo / hz).round() as usize).max(1);
            let b = ((hi / hz).round() as usize).min(mag.len() - 1);
            mag[a..=b].iter().sum::<f32>() / (b - a + 1) as f32
        };
        let raw = [band(BASS), band(MID), band(HIGH)];
        let bass = self.bands[0].norm(raw[0], dt);
        let mid = self.bands[1].norm(raw[1], dt);
        let high = self.bands[2].norm(raw[2], dt);

        self.since_beat += Duration::from_secs_f32(dt);
        // A beat is an onset: loud against the recent average, and rising.
        let rising = bass > self.prev_bass + 0.1;
        self.prev_bass = bass;
        if rising && bass > self.avg_bass * 1.25 + 0.06 && bass > 0.2 && self.since_beat >= BEAT_GAP
        {
            self.since_beat = Duration::ZERO;
            self.frame.beats += 1;
            self.frame.beat = bass;
        }
        self.avg_bass += (bass - self.avg_bass) * (dt * 1.2).min(1.0);

        let mut spectrum = vec![0.0; BARS];
        let mut loudest = 0.0f32;
        for (c, v) in spectrum.iter_mut().enumerate() {
            let f0 = 40.0 * 300f32.powf(c as f32 / BARS as f32);
            let f1 = 40.0 * 300f32.powf((c + 1) as f32 / BARS as f32);
            let a = (f0 / hz) as usize;
            let b = ((f1 / hz) as usize).max(a).min(mag.len() - 1);
            *v = mag[a..=b].iter().copied().fold(0.0, f32::max);
            loudest = loudest.max(*v);
        }
        self.spec_peak.norm(loudest, dt);
        let peak = self.spec_peak.peak;
        for v in &mut spectrum {
            *v = if *v <= FLOOR {
                0.0
            } else {
                (*v / peak).clamp(0.0, 1.0).powf(1.6)
            };
        }

        self.frame.bass = bass;
        self.frame.mid = mid;
        self.frame.high = high;
        self.frame.spectrum = spectrum;
    }
}

/// Programs that can record the output, tried in order.
fn recorders() -> Vec<(&'static str, Command)> {
    let rate = RATE.to_string();
    let mut pw = Command::new("pw-record");
    pw.args(["--rate", &rate, "--channels", "1", "--format", "f32"])
        .args(["-P", "{ stream.capture.sink = true }", "-"]);
    let mut pa = Command::new("parec");
    pa.args(["--raw", "--format=float32le", "--channels=1"])
        .arg(format!("--rate={rate}"))
        .args(["-d", "@DEFAULT_MONITOR@"]);
    vec![("pw-record", pw), ("parec", pa)]
}

/// The running capture; dropping it stops the recorder.
pub struct Capture {
    child: Arc<Mutex<Option<Child>>>,
    pub frames: watch::Receiver<AudioFrame>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Capture {
    /// Starts recording what the system plays.
    pub fn start() -> Capture {
        Self::start_with(recorders())
    }

    /// A built-in beat for `--simulate` and demos: 76 bpm kick, bass, hats
    /// and a slow pad, analysed like real sound.
    pub fn demo() -> Capture {
        let (tx, frames) = watch::channel(AudioFrame::default());
        let _ = std::thread::Builder::new()
            .name("eyemon-audio".into())
            .spawn(move || {
                let mut beat = DemoBeat::default();
                let mut analyzer = Analyzer::new();
                let mut buf = vec![0.0; HOP];
                let hop = Duration::from_secs_f64(HOP as f64 / f64::from(RATE));
                let mut next = Instant::now();
                loop {
                    beat.fill(&mut buf);
                    if analyzer.push(&buf) {
                        let mut f = analyzer.frame().clone();
                        f.source = "demo beat · 76 bpm".into();
                        if tx.send(f).is_err() {
                            return;
                        }
                    }
                    next += hop;
                    std::thread::sleep(next.saturating_duration_since(Instant::now()));
                }
            });
        Capture {
            child: Arc::new(Mutex::new(None)),
            frames,
        }
    }

    fn start_with(programs: Vec<(&'static str, Command)>) -> Capture {
        let (tx, frames) = watch::channel(AudioFrame::default());
        let mut errors = Vec::new();
        for (name, mut cmd) in programs {
            match cmd
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let out = child.stdout.take();
                    let child = Arc::new(Mutex::new(Some(child)));
                    if let Some(out) = out {
                        let _ = std::thread::Builder::new()
                            .name("eyemon-audio".into())
                            .spawn(move || read(out, name, &tx));
                    }
                    return Capture { child, frames };
                }
                Err(e) => errors.push(format!("{name}: {e}")),
            }
        }
        let _ = tx.send(AudioFrame {
            error: Some(format!("no recorder ({})", errors.join("; "))),
            ..AudioFrame::default()
        });
        Capture {
            child: Arc::new(Mutex::new(None)),
            frames,
        }
    }
}

/// Synthesizes the demo beat (as in `zen.html`).
#[derive(Debug, Default)]
pub struct DemoBeat {
    n: u64,
    noise: u32,
}

impl DemoBeat {
    pub fn fill(&mut self, out: &mut [f32]) {
        use std::f32::consts::TAU;
        let rate = RATE as f32;
        // Eighth notes at 76 bpm.
        let step = (60.0 / 76.0 / 2.0 * rate) as u64;
        let roots = [55.0f32, 43.65, 65.41, 49.0];
        for s in out.iter_mut() {
            let i = self.n % step;
            let k = self.n / step;
            let (pos, bar) = (k % 8, (k / 8) % 4);
            let t = i as f32 / rate;
            let root = roots[bar as usize];
            let mut v = 0.0;
            if pos == 0 || pos == 4 || (pos == 7 && bar % 2 == 1) {
                // Kick: a falling sine.
                let f = 42.0 + 98.0 * (-t * 25.0).exp();
                v += 0.9 * (TAU * f * t).sin() * (-t * 9.0).exp();
            }
            let time = self.n as f32 / rate;
            v += 0.12 * (TAU * root * time).sin() * (0.6 + 0.4 * (time * 0.4).sin());
            v += 0.05 * (TAU * root * 4.0 * time).sin() * (0.5 + 0.5 * (time * 0.13).sin());
            // Hats: noise bursts.
            self.noise = self
                .noise
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            let white = (self.noise >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
            let hat = if pos % 2 == 0 { 0.05 } else { 0.08 };
            v += hat * white * (-t * 60.0).exp();
            *s = v;
            self.n += 1;
        }
    }
}

fn read(mut out: impl Read, name: &str, tx: &watch::Sender<AudioFrame>) {
    let mut analyzer = Analyzer::new();
    let mut bytes = vec![0u8; HOP * 4];
    let mut samples = Vec::with_capacity(HOP);
    let started = Instant::now();
    let mut got = false;
    loop {
        if out.read_exact(&mut bytes).is_err() {
            break;
        }
        got = true;
        samples.clear();
        samples.extend(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b)),
        );
        if analyzer.push(&samples) {
            let mut f = analyzer.frame().clone();
            f.source = format!("system audio ({name})");
            if tx.send(f).is_err() {
                return;
            }
        }
    }
    // Closed by drop, or the recorder failed.
    let why = if got {
        format!("{name} stopped")
    } else {
        format!(
            "{name} gave no sound after {:.0}s (is PipeWire running?)",
            started.elapsed().as_secs_f32()
        )
    };
    let _ = tx.send(AudioFrame {
        error: Some(why),
        ..AudioFrame::default()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, amp: f32, n: usize, offset: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f32::consts::TAU * hz * (i + offset) as f32 / RATE as f32).sin())
            .collect()
    }

    #[test]
    fn silence_is_zero() {
        let mut a = Analyzer::new();
        a.push(&vec![0.0; N * 2]);
        let f = a.frame();
        assert_eq!((f.bass, f.mid, f.high, f.beats), (0.0, 0.0, 0.0, 0));
        assert!(f.spectrum.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn bands_follow_the_tone() {
        let mut a = Analyzer::new();
        // Long enough for the peak of the onset click to decay.
        a.push(&tone(80.0, 0.5, RATE as usize * 4, 0));
        let f = a.frame().clone();
        assert!(f.bass > 0.8 && f.mid < 0.3 && f.high < 0.1, "{f:?}");
        let mut a = Analyzer::new();
        a.push(&tone(5000.0, 0.5, RATE as usize * 4, 0));
        let f = a.frame().clone();
        assert!(f.high > 0.8 && f.bass < 0.1, "{f:?}");
        // The loudest bar sits where 5 kHz is on the log scale.
        let top = f
            .spectrum
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        let expect = ((5000.0f32 / 40.0).ln() / 300f32.ln() * BARS as f32) as usize;
        assert!(top.abs_diff(expect) <= 1, "bar {top}, expected {expect}");
    }

    #[test]
    fn kicks_are_beats_and_a_steady_tone_is_not() {
        // A 100 Hz kick of 60 ms every 500 ms (120 bpm), silence in between.
        let mut a = Analyzer::new();
        let mut t = 0;
        for _ in 0..8 {
            let mut chunk = tone(100.0, 0.8, RATE as usize * 60 / 1000, t);
            chunk.resize(RATE as usize / 2, 0.0);
            t += chunk.len();
            a.push(&chunk);
        }
        let beats = a.frame().beats;
        assert!((6..=8).contains(&beats), "{beats} beats");

        let mut a = Analyzer::new();
        a.push(&tone(100.0, 0.8, RATE as usize * 4, 0));
        assert!(a.frame().beats <= 1, "{} beats", a.frame().beats);
    }

    #[test]
    fn the_demo_beat_has_beats() {
        let mut beat = DemoBeat::default();
        let mut a = Analyzer::new();
        let mut buf = vec![0.0; HOP];
        // Eight seconds: a kick every 1.58 s, plus one on odd bars.
        for _ in 0..(8 * RATE as usize / HOP) {
            beat.fill(&mut buf);
            a.push(&buf);
        }
        let beats = a.frame().beats;
        assert!((5..=8).contains(&beats), "{beats} beats");
    }

    #[test]
    fn capture_reads_a_recorder_and_reports_a_missing_one() {
        // A fake recorder: 0.25 s of a loud 100 Hz tone as f32 on stdout.
        let mut cmd = Command::new("python3");
        cmd.args([
            "-c",
            "import sys,math,struct\n\
             d=b''.join(struct.pack('<f',0.8*math.sin(2*math.pi*100*i/48000)) for i in range(12000))\n\
             sys.stdout.buffer.write(d); sys.stdout.flush()\n\
             import time; time.sleep(0.5)",
        ]);
        let mut c = Capture::start_with(vec![("fake", cmd)]);
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_bass = false;
        while Instant::now() < deadline {
            let f = c.frames.borrow_and_update().clone();
            saw_bass |= f.bass > 0.5 && f.source.contains("fake");
            if f.error.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(saw_bass);
        assert_eq!(c.frames.borrow().error.as_deref(), Some("fake stopped"));

        let c = Capture::start_with(vec![("nope", Command::new("/nonexistent/recorder"))]);
        assert!(
            c.frames
                .borrow()
                .error
                .as_deref()
                .unwrap()
                .starts_with("no recorder (nope:")
        );
    }
}
