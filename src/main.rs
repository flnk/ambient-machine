#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
mod app;
mod audio;
mod engine;

use engine::{Engine, Params, WORLDS};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

fn usage() {
    println!(
        "Ambient: generative ambient machine\n\n\
         ambient                       start the app\n\
         ambient render [options]      render to a WAV file without opening a window\n\n\
         render options:\n  \
           --secs N      length in seconds (default 600)\n  \
           --world NAME  fog | space | night (default: saved one)\n  \
           --seed N      random seed, same seed gives the same piece\n  \
           --defaults    ignore saved settings (EQ, reverb, ...)\n  \
           --out FILE    output path (default ambient-render.wav)"
    );
}

fn render(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let (mut secs, mut seed, mut out) = (600.0f32, 1u64, "ambient-render.wav".to_string());
    let (mut world, mut defaults) = (None, false);
    let mut i = 0;
    while i < args.len() {
        let val = |i: usize| args.get(i + 1).cloned().ok_or_else(|| format!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--secs" => { secs = val(i)?.parse()?; i += 1 }
            "--seed" => { seed = val(i)?.parse()?; i += 1 }
            "--out" => { out = val(i)?; i += 1 }
            "--world" => {
                let n = val(i)?;
                world = Some(WORLDS.iter().position(|w| w.name == n).ok_or("unknown world")?);
                i += 1
            }
            "--defaults" => defaults = true,
            "-h" | "--help" => { usage(); return Ok(()) }
            o => return Err(format!("unknown option {o}").into()),
        }
        i += 1;
    }
    let sr = 48000u32;
    let p = Arc::new(Params::new());
    if !defaults {
        app::Config::load().apply(&p);
    }
    if let Some(w) = world {
        p.world.store(w, Relaxed);
    }
    p.playing.store(true, Relaxed);
    let mut e = Engine::new(sr as f32, p, seed, None, None);
    let spec = hound::WavSpec { channels: 2, sample_rate: sr, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(&out, spec)?;
    let total = (secs * sr as f32) as usize;
    let (mut l, mut r) = (vec![0f32; 1024], vec![0f32; 1024]);
    let mut done = 0;
    while done < total {
        let n = 1024.min(total - done);
        e.process(&mut l[..n], &mut r[..n]);
        for k in 0..n {
            w.write_sample((l[k].clamp(-1.0, 1.0) * 8_388_607.0) as i32)?;
            w.write_sample((r[k].clamp(-1.0, 1.0) * 8_388_607.0) as i32)?;
        }
        done += n;
    }
    w.finalize()?;
    println!("wrote {out} ({secs} s)");
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(|s| s.as_str()) {
        Some("render") => return render(&args[1..]),
        Some("-h") | Some("--help") => { usage(); return Ok(()) }
        _ => {}
    }
    let options = eframe::NativeOptions { viewport: app::viewport(), ..Default::default() };
    eframe::run_native("Ambient", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
        .map_err(|e| format!("{e}").into())
}
