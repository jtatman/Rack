//! microrack-gui CLI.
//!
//!   microrack-gui screenshot [out.png]   # headless CPU render to PNG (always)
//!   microrack-gui run                     # live GL window (build with --features gl)

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str).unwrap_or("screenshot") {
        "screenshot" => {
            let out = args
                .get(2)
                .cloned()
                .unwrap_or_else(|| "microrack-ui.png".to_string());
            let (width, height) = (240u32, 380u32);
            let samples = microrack_gui::scope_samples(width as usize);
            match microrack_gui::screenshot(&out, width, height, &samples) {
                Ok(()) => eprintln!("wrote {out}  ({width}x{height})"),
                Err(e) => {
                    eprintln!("screenshot failed: {e}");
                    std::process::exit(1);
                }
            }
        }
        "run" => {
            #[cfg(feature = "gl")]
            {
                microrack_gui::run();
            }
            #[cfg(not(feature = "gl"))]
            {
                eprintln!("built without GL; rebuild with `--features gl` (needs a display/GPU)");
            }
        }
        _ => {
            eprintln!("usage: microrack-gui [screenshot <out.png> | run]");
            std::process::exit(2);
        }
    }
}
