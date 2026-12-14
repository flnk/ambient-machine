//! cpal output stream wrapper.

use crate::engine::{Engine, Ev, Meter, Params};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

/// Interleaved stereo tap used by the recorder.
pub struct Rec {
    pub on: AtomicBool,
    pub buf: Mutex<Vec<f32>>,
}
impl Rec {
    pub fn new() -> Self {
        Self { on: AtomicBool::new(false), buf: Mutex::new(Vec::with_capacity(48000 * 2 * 4)) }
    }
}

#[allow(dead_code)]
pub struct Audio {
    pub stream: cpal::Stream,
    pub sr: f32,
    pub device: String,
}

pub fn start(p: Arc<Params>, meter: Arc<Meter>, tx: SyncSender<Ev>, rec: Arc<Rec>, seed: u64) -> Result<Audio, String> {
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or("no audio output device found")?;
    let name = dev.name().unwrap_or_else(|_| "default".into());
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let sr = cfg.sample_rate().0 as f32;
    let ch = cfg.channels() as usize;
    let fmt = cfg.sample_format();
    let config: cpal::StreamConfig = cfg.into();
    let eng = Engine::new(sr, p, seed, Some(meter), Some(tx));
    let stream = match fmt {
        SampleFormat::F32 => build::<f32>(&dev, &config, ch, eng, rec),
        SampleFormat::I16 => build::<i16>(&dev, &config, ch, eng, rec),
        SampleFormat::U16 => build::<u16>(&dev, &config, ch, eng, rec),
        SampleFormat::I32 => build::<i32>(&dev, &config, ch, eng, rec),
        f => Err(format!("unsupported sample format {f:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Audio { stream, sr, device: name })
}

fn build<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    ch: usize,
    mut eng: Engine,
    rec: Arc<Rec>,
) -> Result<cpal::Stream, String> {
    let mut l = vec![0f32; 4096];
    let mut r = vec![0f32; 4096];
    dev.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let frames = data.len() / ch;
            let mut done = 0;
            while done < frames {
                let n = (frames - done).min(l.len());
                eng.process(&mut l[..n], &mut r[..n]);
                if rec.on.load(Relaxed) {
                    if let Ok(mut b) = rec.buf.try_lock() {
                        for i in 0..n {
                            b.push(l[i]);
                            b.push(r[i]);
                        }
                    }
                }
                for i in 0..n {
                    let f = &mut data[(done + i) * ch..(done + i + 1) * ch];
                    if ch == 1 {
                        f[0] = T::from_sample(0.5 * (l[i] + r[i]));
                    } else {
                        f[0] = T::from_sample(l[i]);
                        f[1] = T::from_sample(r[i]);
                        for c in f[2..].iter_mut() {
                            *c = T::from_sample(0.0);
                        }
                    }
                }
                done += n;
            }
        },
        |e| eprintln!("audio stream error: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

/// Open the output device on a helper thread so the window appears immediately.
/// The stream lives (and is kept alive) on that thread.
pub fn spawn(p: Arc<Params>, meter: Arc<Meter>, tx: SyncSender<Ev>, rec: Arc<Rec>, seed: u64) -> std::sync::mpsc::Receiver<Result<f32, String>> {
    let (rtx, rrx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("audio-init".into()).spawn(move || match start(p, meter, tx, rec, seed) {
        Ok(a) => {
            let _ = rtx.send(Ok(a.sr));
            let _keep = a;
            loop {
                std::thread::park();
            }
        }
        Err(e) => {
            let _ = rtx.send(Err(e));
        }
    });
    rrx
}
