//! microrack CLI.
//!
//!   microrack render [out.wav] [seconds]   # offline render (always available)
//!   microrack play [seconds]               # live audio (build with --features live)

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("render");
    let sample_rate = 44_100.0_f32;

    match cmd {
        "render" => {
            let out = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| "microrack-demo.wav".to_string());
            let seconds: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(5.0);

            let mut patch = microrack_app::demo_patch(sample_rate);
            let buf = microrack_app::render(&mut patch, seconds, sample_rate);
            microrack_app::write_wav(&out, &buf, sample_rate as u32).expect("failed to write WAV");
            eprintln!(
                "rendered {seconds}s -> {out}  ({} samples @ {sample_rate} Hz)",
                buf.len()
            );
        }
        "generate" => {
            let out = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| "microrack-generative.wav".to_string());
            let seconds: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(20.0);
            // Optional 4th arg pins the seed (reproducible); otherwise entropy.
            let seed: u64 = args
                .get(4)
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(microrack_app::entropy_seed);
            let mut controls = microrack_app::GenerativeControls::default();
            if let Some(scale) = args.get(5).and_then(|s| s.parse::<usize>().ok()) {
                controls.scale = scale; // 0=chromatic 1=major 2=minor 3=min-pent 4=maj-pent
            }

            let mut patch = microrack_app::generative_patch_controlled(sample_rate, seed, controls);
            let buf = microrack_app::render(&mut patch, seconds, sample_rate);
            microrack_app::write_wav(&out, &buf, sample_rate as u32).expect("failed to write WAV");
            eprintln!(
                "generated {seconds}s (seed {seed}, scale {}) -> {out}  ({} samples)",
                controls.scale,
                buf.len()
            );
        }
        "midi" => {
            let out = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| "microrack-midi.wav".to_string());
            let seconds: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(6.0);

            let buf = microrack_app::render_midi_demo(seconds, sample_rate);
            microrack_app::write_wav(&out, &buf, sample_rate as u32).expect("failed to write WAV");
            eprintln!(
                "rendered MIDI melody demo -> {out}  ({} samples @ {sample_rate} Hz)",
                buf.len()
            );
        }
        "poly" => {
            let out = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| "microrack-poly.wav".to_string());
            let seconds: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(6.0);

            let buf = microrack_app::render_poly_midi_demo(seconds, sample_rate);
            microrack_app::write_wav(&out, &buf, sample_rate as u32).expect("failed to write WAV");
            eprintln!(
                "rendered polyphonic MIDI chords -> {out}  ({} samples @ {sample_rate} Hz)",
                buf.len()
            );
        }
        "play" => {
            let seconds: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(10.0);
            // Optional 3rd arg: MIDI input port name substring (e.g. "nanoPAD2", "CRAVE").
            let midi_filter = args.get(3).map(String::as_str);
            #[cfg(feature = "live")]
            {
                microrack_app::play(sample_rate, seconds, midi_filter);
            }
            #[cfg(not(feature = "live"))]
            {
                let _ = (seconds, midi_filter);
                eprintln!(
                    "built without live audio. Rebuild with `--features live`, \
                     or render a file:  microrack render out.wav"
                );
            }
        }
        "midimon" => {
            // microrack midimon [port-substring] [seconds] — print incoming MIDI.
            let filter = args.get(2).map(String::as_str);
            let seconds: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10.0);
            #[cfg(feature = "midi")]
            {
                microrack_app::monitor_midi(filter, seconds);
            }
            #[cfg(not(feature = "midi"))]
            {
                let _ = (filter, seconds);
                eprintln!("built without MIDI. Rebuild with `--features midi`.");
            }
        }
        "midiout" => {
            // microrack midiout [out-port] [secs] [seed] [scale] — the generative
            // engine plays an external synth over a hardware MIDI OUT port.
            let out_port = args.get(2).map(String::as_str);
            let seconds: f32 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(20.0);
            let seed: u64 = args
                .get(4)
                .and_then(|s| s.parse().ok())
                .unwrap_or_else(microrack_app::entropy_seed);
            // Scale: 0=chromatic 1=major 2=minor 3=min-pent 4=maj-pent.
            let scale: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(3);
            #[cfg(feature = "midi")]
            {
                microrack_app::send_generative_midi(seconds, out_port, seed, scale);
            }
            #[cfg(not(feature = "midi"))]
            {
                let _ = (out_port, seconds, seed, scale);
                eprintln!("built without MIDI. Rebuild with `--features midi`.");
            }
        }
        "patches" => {
            // List the curated presets (ready patches) and how to select one.
            println!("microrack presets — pick with `microrack run <name>` or MICRORACK_PATCH=<name>:");
            for p in microrack_app::Preset::ALL {
                println!("  {:<6}  {}", p.name(), p.description());
            }
        }
        "modules" => {
            // List the fixed module set the presets are wired from.
            println!(
                "microrack module set — {} fixed modules (no dynamic loading):",
                microrack_app::MODULES.len()
            );
            for (name, desc) in microrack_app::MODULES {
                println!("  {name:<9} {desc}");
            }
        }
        "run" => {
            // microrack run [preset|audio|midi] [port] [--web[=PORT]] — the
            // long-running box, the boot/daemon entry point. Reads MICRORACK_* env
            // for config; the 1st positional overrides the preset
            // (drift/bloom/haze/poly/mono) or, for backward compatibility, the
            // generative mode (audio/midi); the 2nd overrides the MIDI port (out
            // for midi mode, in for a playable preset). `--web[=PORT]` serves the
            // web control surface (default port if none given).
            #[cfg(feature = "live")]
            {
                let mut config = microrack_app::RunConfig::from_env();
                // Split flags (--foo) from positionals so a flag never gets read
                // as the preset or the MIDI port.
                let mut positionals = Vec::new();
                for a in &args[2..] {
                    if let Some(rest) = a.strip_prefix("--web") {
                        let port = rest
                            .strip_prefix('=')
                            .and_then(microrack_app::parse_web_port)
                            .unwrap_or(microrack_app::DEFAULT_WEB_PORT);
                        config.web = Some(port);
                    } else if a.starts_with("--") {
                        eprintln!("ignoring unknown flag '{a}'");
                    } else {
                        positionals.push(a);
                    }
                }
                if let Some(a) = positionals.first() {
                    if let Some(p) = microrack_app::Preset::parse(a) {
                        config.preset = p;
                    } else if let Some(m) = microrack_app::RunMode::parse(a) {
                        config.mode = m;
                    } else {
                        eprintln!(
                            "unknown preset/mode '{a}'; run `microrack patches` to list presets"
                        );
                    }
                }
                if let Some(p) = positionals.get(1) {
                    config.midi_port = Some((*p).clone());
                }
                microrack_app::run(config);
            }
            #[cfg(not(feature = "live"))]
            {
                eprintln!("built without live audio. Rebuild with `--features \"live midi\"`.");
            }
        }
        _ => {
            eprintln!(
                "usage: microrack [render | generate | midi | poly <out.wav> [secs] \
                 | play [secs] [midi-port] | midimon [midi-port] [secs] \
                 | midiout [out-port] [secs] [seed] [scale] \
                 | patches | modules \
                 | run [preset|audio|midi] [port] [--web[=PORT]]]"
            );
            std::process::exit(2);
        }
    }
}
