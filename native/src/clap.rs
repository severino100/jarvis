//! Two claps wake the voice. A background thread listens to the microphone only while no conversation is on (the
//! voice owns the microphone then) and looks for two short, sharp bursts of sound; no audio is recorded, kept or
//! sent anywhere, and no speech recognition runs: only the loudness of each 10 ms is looked at.

use crate::voice::Voice;
use rodio::Source;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

/// The clap listener has the microphone open. The voice waits for it to let go (`wait_for_mic`).
static HOLDING: AtomicBool = AtomicBool::new(false);

/// Called before the voice opens the microphone: gives the clap listener up to 2 s to close its own stream.
pub fn wait_for_mic() {
    let t = Instant::now();
    while HOLDING.load(Ordering::SeqCst) && t.elapsed() < Duration::from_secs(2) {
        thread::sleep(Duration::from_millis(20));
    }
}

const FRAME_MS: u64 = 10;
/// A clap is louder than this many times the room noise, and never quieter than the floor (a quiet laptop microphone
/// rests around 0.001).
const OVER_NOISE: f32 = 8.0;
const FLOOR: f32 = 0.03;
/// A clap ends when the level falls under this share of the threshold.
const END_SHARE: f32 = 0.4;
/// Longer than this is speech, music or a door, not a clap.
const MAX_CLAP_FRAMES: u32 = 15;
const GAP_MIN_MS: u64 = 150;
const GAP_MAX_MS: u64 = 800;
/// A third clap, or applause, within this window cancels (two claps exactly).
const WINDOW_MS: u64 = 1200;
const COOLDOWN_MS: u64 = 3000;
/// A pair is confirmed this long after the second clap, if no third one came.
const SETTLE_MS: u64 = 400;

/// The detector, fed one loudness value (RMS of 10 ms) at a time. Time is counted in frames, so it is testable.
pub struct Detector {
    bg: Option<f32>,
    prev: f32,
    t: u64,
    in_clap: bool,
    frames: u32,
    too_long: bool,
    claps: Vec<u64>,
    quiet_until: u64,
}

impl Default for Detector {
    fn default() -> Self {
        Self { bg: None, prev: 0.0, t: 0, in_clap: false, frames: 0, too_long: false, claps: Vec::new(), quiet_until: 0 }
    }
}

impl Detector {
    fn threshold(&self) -> f32 {
        (self.bg.unwrap_or(0.0) * OVER_NOISE).max(FLOOR)
    }

    /// True on the frame where a pair of claps is confirmed (`SETTLE_MS` after the second one).
    pub fn push(&mut self, e: f32) -> bool {
        self.t += FRAME_MS;
        let thr = self.threshold();
        let mut fire = false;
        if self.in_clap {
            self.frames += 1;
            if e < thr * END_SHARE {
                self.in_clap = false;
                if !self.too_long {
                    self.register();
                }
            } else if self.frames > MAX_CLAP_FRAMES {
                self.too_long = true;
                self.claps.clear();
            }
        } else if e > thr && self.prev < thr * END_SHARE && self.t >= self.quiet_until {
            // A clap starts from near silence in one 10 ms step; speech ramps up.
            self.in_clap = true;
            self.too_long = false;
            self.frames = 1;
        }
        if !self.in_clap && self.settled() {
            fire = true;
        }
        if !self.in_clap && e < thr {
            // The room noise, followed slowly (and quickly in the first second).
            let k = if self.t < 1000 { 0.1 } else { 0.005 };
            self.bg = Some(self.bg.map_or(e, |b| b * (1.0 - k) + e * k));
        }
        self.prev = e;
        fire
    }

    /// A clap ended. A good pair is not reported at once: it waits `SETTLE_MS` for a third clap (applause).
    fn register(&mut self) {
        let now = self.t;
        self.claps.retain(|c| now - c <= WINDOW_MS);
        self.claps.push(now);
        match self.claps.as_slice() {
            [_] => {}
            [a, b] if (GAP_MIN_MS..=GAP_MAX_MS).contains(&(b - a)) => {}
            [_, _] => {
                // Too close or too far apart: the second one may be the first of a real pair.
                self.claps.remove(0);
            }
            _ => {
                // Three or more: applause, not a signal.
                self.claps.clear();
                self.quiet_until = now + COOLDOWN_MS;
            }
        }
    }

    /// The pair stood for `SETTLE_MS` with no third clap.
    fn settled(&mut self) -> bool {
        match self.claps.as_slice() {
            [a, b] if (GAP_MIN_MS..=GAP_MAX_MS).contains(&(b - a)) && self.t - b >= SETTLE_MS => {
                self.claps.clear();
                self.quiet_until = self.t + COOLDOWN_MS;
                true
            }
            _ => false,
        }
    }
}

/// Starts the listener (once, at startup). It follows the setting `claps`, so turning it off in Definições takes
/// effect within a second and releases the microphone.
pub fn start(voice: Voice) {
    thread::spawn(move || loop {
        if !crate::settings::load().claps || voice.with(|s| s.on) {
            thread::sleep(Duration::from_millis(700));
            continue;
        }
        let mic = match crate::voice::open_mic() {
            Ok(m) => m,
            Err(_) => {
                thread::sleep(Duration::from_secs(10));
                continue;
            }
        };
        let (rate, ch) = (mic.sample_rate().get() as usize, mic.channels().get() as usize);
        let frame = (rate * FRAME_MS as usize / 1000).max(1);
        let mut it = mic.into_iter();
        let mut det = Detector::default();
        HOLDING.store(true, Ordering::SeqCst);
        let mut frames = 0u32;
        'listen: loop {
            let mut sum = 0.0f32;
            for _ in 0..frame {
                let mut s = 0.0;
                for _ in 0..ch {
                    match it.next() {
                        Some(x) => s += x,
                        None => break 'listen,
                    }
                }
                let m = s / ch as f32;
                sum += m * m;
            }
            if det.push((sum / frame as f32).sqrt()) {
                voice.wake();
                break 'listen;
            }
            // A conversation started by hotkey releases the microphone within 10 ms; the setting is read twice a second.
            frames += 1;
            if voice.with(|s| s.on) || (frames % 50 == 0 && !crate::settings::load().claps) {
                break 'listen;
            }
        }
        // The microphone is closed before the conversation opens its own: two streams on one device make some
        // drivers end the first ("O microfone deixou de responder").
        drop(it);
        HOLDING.store(false, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(300));
    });
}

/// Dev aid (`jarvis --clap-test`): for 20 seconds prints the noise floor and every clap pair it hears, to tune the
/// thresholds on a given microphone.
pub fn test() -> Result<(), String> {
    let mic = crate::voice::open_mic()?;
    let (rate, ch) = (mic.sample_rate().get() as usize, mic.channels().get() as usize);
    let frame = (rate * FRAME_MS as usize / 1000).max(1);
    let mut it = mic.into_iter();
    let mut det = Detector::default();
    let (mut loudest, mut pairs) = (0.0f32, 0);
    println!("A ouvir 20 s: bate palmas duas vezes.");
    for n in 0..(20_000 / FRAME_MS) {
        let mut sum = 0.0f32;
        for _ in 0..frame * ch {
            sum += it.next().ok_or("O microfone deixou de responder.")?.powi(2);
        }
        let e = (sum / (frame * ch) as f32).sqrt();
        loudest = loudest.max(e);
        if det.push(e) {
            pairs += 1;
            println!("duas palmas às {:.1}s (limiar {:.3}, ruído {:.4})", n as f32 * FRAME_MS as f32 / 1000.0, det.threshold(), det.bg.unwrap_or(0.0));
        }
    }
    println!("fim: {pairs} pares, o mais alto em 10 ms: {loudest:.3}, limiar atual {:.3}", det.threshold());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `script` (value, frames) through the detector; returns the frame times where it fired.
    fn run(script: &[(f32, u32)]) -> Vec<u64> {
        let mut d = Detector::default();
        let mut fired = Vec::new();
        for &(v, n) in script {
            for _ in 0..n {
                if d.push(v) {
                    fired.push(d.t);
                }
            }
        }
        fired
    }

    const QUIET: f32 = 0.002;
    const CLAP: f32 = 0.3;

    #[test]
    fn two_claps_fire_once() {
        // 1.5 s of room, clap (30 ms), 350 ms, clap, room.
        let f = run(&[(QUIET, 150), (CLAP, 3), (QUIET, 35), (CLAP, 3), (QUIET, 100)]);
        assert_eq!(f.len(), 1);
    }

    #[test]
    fn one_clap_does_not() {
        assert!(run(&[(QUIET, 150), (CLAP, 3), (QUIET, 300)]).is_empty());
    }

    #[test]
    fn three_claps_do_not() {
        let f = run(&[(QUIET, 150), (CLAP, 3), (QUIET, 30), (CLAP, 3), (QUIET, 30), (CLAP, 3), (QUIET, 100)]);
        assert!(f.is_empty());
    }

    #[test]
    fn claps_too_far_apart_do_not() {
        assert!(run(&[(QUIET, 150), (CLAP, 3), (QUIET, 150), (CLAP, 3), (QUIET, 100)]).is_empty());
    }

    #[test]
    fn claps_too_close_do_not() {
        assert!(run(&[(QUIET, 150), (CLAP, 2), (QUIET, 6), (CLAP, 2), (QUIET, 100)]).is_empty());
    }

    #[test]
    fn long_loud_sound_is_not_a_clap() {
        // Two 400 ms bursts (speech, music): too long.
        assert!(run(&[(QUIET, 150), (CLAP, 40), (QUIET, 30), (CLAP, 40), (QUIET, 100)]).is_empty());
    }

    #[test]
    fn a_noisy_room_raises_the_bar() {
        // Room noise 0.02: a bump to 0.1 is under 8× the noise, so it is not a clap.
        assert!(run(&[(0.02, 150), (0.1, 3), (0.02, 35), (0.1, 3), (0.02, 100)]).is_empty());
    }

    #[test]
    fn cooldown_after_a_pair() {
        // A second pair 1 s after the first is ignored; 3 s later it fires again.
        let f = run(&[(QUIET, 150), (CLAP, 3), (QUIET, 35), (CLAP, 3), (QUIET, 100), (CLAP, 3), (QUIET, 35), (CLAP, 3), (QUIET, 400), (CLAP, 3), (QUIET, 35), (CLAP, 3), (QUIET, 50)]);
        assert_eq!(f.len(), 2);
    }
}
