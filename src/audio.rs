//! Sound output that keeps playing smoothly while spot is in the background.
//!
//! rodio's own output keeps only about 20 ms of sound ready, and cpal's attempt
//! to raise its thread's priority doesn't work (it passes a thread id where
//! Windows wants a handle). So spot opens the output itself: more sound ready,
//! and a priority that really applies.

use rodio::cpal::{
    self,
    traits::{DeviceTrait, HostTrait, StreamTrait},
    BufferSize, FromSample, SampleFormat, SizedSample, StreamConfig,
};
use rodio::dynamic_mixer::{self, DynamicMixerController};
use rodio::Sink;
use std::sync::Arc;

/// How much sound is kept ready, in milliseconds.
const READY_MS: u32 = 150;

pub struct Output {
    mixer: Arc<DynamicMixerController<f32>>,
    _stream: cpal::Stream,
}

impl Output {
    pub fn open() -> Option<Self> {
        let host = cpal::default_host();
        if let Some(o) = host.default_output_device().and_then(|d| Self::on(&d)) {
            return Some(o);
        }
        host.output_devices().ok()?.find_map(|d| Self::on(&d))
    }

    fn on(device: &cpal::Device) -> Option<Self> {
        let supported = device.default_output_config().ok()?;
        let mut config = supported.config();
        config.buffer_size = BufferSize::Fixed(config.sample_rate.0 * READY_MS / 1000);
        Self::build(device, &config, supported.sample_format()).or_else(|| {
            config.buffer_size = BufferSize::Default;
            Self::build(device, &config, supported.sample_format())
        })
    }

    fn build(device: &cpal::Device, config: &StreamConfig, format: SampleFormat) -> Option<Self> {
        match format {
            SampleFormat::F32 => Self::build_as::<f32>(device, config),
            SampleFormat::F64 => Self::build_as::<f64>(device, config),
            SampleFormat::I16 => Self::build_as::<i16>(device, config),
            SampleFormat::I32 => Self::build_as::<i32>(device, config),
            SampleFormat::U8 => Self::build_as::<u8>(device, config),
            _ => None,
        }
    }

    fn build_as<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: &StreamConfig) -> Option<Self> {
        let (mixer, mut out) = dynamic_mixer::mixer::<f32>(config.channels, config.sample_rate.0);
        let mut boosted = false;
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                    if !boosted {
                        boosted = true;
                        win::boost_this_thread();
                    }
                    for d in data.iter_mut() {
                        *d = T::from_sample_(out.next().unwrap_or(0.0));
                    }
                },
                |_| {},
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Self { mixer, _stream: stream })
    }

    /// A new player connected to this output.
    pub fn sink(&self) -> Sink {
        let (sink, out) = Sink::new_idle();
        self.mixer.add(out);
        sink
    }
}

/// Asks Windows not to slow spot down when its window is hidden or minimized.
pub fn full_speed_in_background() {
    win::no_power_throttling();
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;

    #[repr(C)]
    struct PowerThrottling {
        version: u32,
        control: u32,
        state: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetCurrentProcess() -> *mut c_void;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
        fn SetProcessInformation(process: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
    }

    const TIME_CRITICAL: i32 = 15;
    const POWER_THROTTLING_CLASS: i32 = 4;
    const EXECUTION_SPEED: u32 = 1;
    const IGNORE_TIMER_RESOLUTION: u32 = 4;

    pub fn boost_this_thread() -> bool {
        unsafe { SetThreadPriority(GetCurrentThread(), TIME_CRITICAL) != 0 }
    }

    pub fn no_power_throttling() -> bool {
        // "control" picks the settings, "state" 0 turns them off.
        // Older Windows 10 doesn't know the second one, so try without it too.
        [EXECUTION_SPEED | IGNORE_TIMER_RESOLUTION, EXECUTION_SPEED].into_iter().any(|control| {
            let p = PowerThrottling { version: 1, control, state: 0 };
            unsafe {
                SetProcessInformation(
                    GetCurrentProcess(),
                    POWER_THROTTLING_CLASS,
                    &p as *const _ as *const c_void,
                    std::mem::size_of::<PowerThrottling>() as u32,
                ) != 0
            }
        })
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn windows_accepts_both() {
            assert!(super::no_power_throttling());
            assert!(super::boost_this_thread());
        }
    }
}

#[cfg(not(windows))]
mod win {
    pub fn boost_this_thread() {}
    pub fn no_power_throttling() {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Silence that notes when the sound card asks for more.
    struct Probe(Arc<Mutex<Vec<Instant>>>, u32);
    impl Iterator for Probe {
        type Item = f32;
        fn next(&mut self) -> Option<f32> {
            self.1 += 1;
            if self.1 % 64 == 0 {
                self.0.lock().unwrap().push(Instant::now());
            }
            Some(0.0)
        }
    }
    impl rodio::Source for Probe {
        fn current_frame_len(&self) -> Option<usize> { None }
        fn channels(&self) -> u16 { 2 }
        fn sample_rate(&self) -> u32 { 48_000 }
        fn total_duration(&self) -> Option<Duration> { None }
    }

    fn longest_waits(log: &Arc<Mutex<Vec<Instant>>>) -> Vec<u128> {
        std::thread::sleep(Duration::from_secs(12));
        let at = log.lock().unwrap().clone();
        let mut gaps: Vec<u128> = at.windows(2).skip(2000).map(|w| (w[1] - w[0]).as_millis()).collect();
        gaps.sort_unstable_by(|a, b| b.cmp(a));
        gaps.truncate(5);
        gaps
    }

    /// Plays silence on a busy PC, the old way and the new way. A wait longer
    /// than the sound kept ready is a skip you'd hear.
    /// Run: cargo test --release busy_pc -- --ignored --nocapture
    #[test]
    #[ignore]
    fn busy_pc() {
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let n = std::thread::available_parallelism().unwrap().get() * 3;
        for _ in 0..n {
            let stop = stop.clone();
            std::thread::spawn(move || while !stop.load(std::sync::atomic::Ordering::Relaxed) { std::hint::spin_loop() });
        }
        let log = Arc::new(Mutex::new(vec![]));
        let (_s, h) = rodio::OutputStream::try_default().expect("sound device");
        h.play_raw(Probe(log.clone(), 0)).unwrap();
        println!("before: longest waits {:?} ms", longest_waits(&log));
        drop(_s);
        full_speed_in_background();
        let log = Arc::new(Mutex::new(vec![]));
        let out = Output::open().expect("sound device");
        out.mixer.add(Probe(log.clone(), 0));
        println!("after: longest waits {:?} ms, {READY_MS} ms kept ready", longest_waits(&log));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}