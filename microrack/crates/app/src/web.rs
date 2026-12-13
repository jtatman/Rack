//! A tiny, dependency-free HTTP **control surface** for the generative black
//! box: a single self-contained web page with knobs (tempo, filter cutoff,
//! resonance) and selectors (root, scale) that drive the live engine. It speaks
//! a minimal command vocabulary over `GET /set?p=<name>&v=<value>`; the same
//! contract the eventual Android MIDI-surface app will speak.
//!
//! Built only with `--features web` (std `TcpListener`, no external crate). The
//! page pushes [`Control`](crate::Control) changes into a shared
//! [`ControlQueue`](crate::ControlQueue) that the audio thread drains — no engine
//! internals are touched off the audio thread.
//!
//! No authentication: it binds `0.0.0.0` so a phone/laptop on the LAN can reach
//! it, and is meant for a trusted home network, not the open internet.

use crate::{Control, ControlQueue, GenerativeControls};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use microrack_modules::quantize::SCALES;

/// The current value of every control the surface exposes — rendered as the
/// initial knob/selector positions and returned by `GET /state`.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceState {
    pub tempo: f32,
    pub root: u8,
    pub scale: usize,
    pub cutoff: f32,
    pub resonance: f32,
}

impl SurfaceState {
    /// Seed the surface from the run's starting controls (and the VCF defaults,
    /// which the generative graph starts at).
    pub fn from_controls(c: &GenerativeControls) -> Self {
        Self {
            tempo: c.clock_rate,
            root: c.root,
            scale: c.scale,
            cutoff: 1000.0,    // Vcf::new default base cutoff
            resonance: 0.2,    // Vcf::new default resonance
        }
    }

    /// Serialize to a small JSON object (hand-rolled — no serde dependency).
    fn to_json(self) -> String {
        format!(
            "{{\"tempo\":{:.3},\"root\":{},\"scale\":{},\"cutoff\":{:.1},\"resonance\":{:.3}}}",
            self.tempo, self.root, self.scale, self.cutoff, self.resonance
        )
    }
}

/// Split a request line (`"GET /set?p=tempo&v=3 HTTP/1.1"`) into its path and
/// decoded query pairs. Returns `None` if it isn't a well-formed request line.
pub(crate) fn parse_target(line: &str) -> Option<(String, Vec<(String, String)>)> {
    let mut parts = line.split_whitespace();
    let _method = parts.next()?;
    let target = parts.next()?;

    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let params = query
        .split('&')
        .filter(|s| !s.is_empty())
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((k.to_string(), v.to_string()))
        })
        .collect();
    Some((path.to_string(), params))
}

/// Interpret a `p`/`v` pair, clamp it, update `state`, and return the [`Control`]
/// to enqueue. Returns `None` for an unknown parameter or unparseable value.
pub(crate) fn apply_set(state: &mut SurfaceState, p: &str, v: &str) -> Option<Control> {
    match p {
        "tempo" => {
            let hz = v.parse::<f32>().ok()?.clamp(0.1, 30.0);
            state.tempo = hz;
            Some(Control::Tempo(hz))
        }
        "root" => {
            let n = (v.parse::<i64>().ok()?.rem_euclid(12)) as u8;
            state.root = n;
            Some(Control::Root(n))
        }
        "scale" => {
            let s = (v.parse::<i64>().ok()?.max(0) as usize).min(SCALES.len() - 1);
            state.scale = s;
            Some(Control::Scale(s))
        }
        "cutoff" => {
            let hz = v.parse::<f32>().ok()?.clamp(20.0, 20_000.0);
            state.cutoff = hz;
            Some(Control::Cutoff(hz))
        }
        "resonance" => {
            let r = v.parse::<f32>().ok()?.clamp(0.0, 0.99);
            state.resonance = r;
            Some(Control::Resonance(r))
        }
        _ => None,
    }
}

/// Start the control surface on `0.0.0.0:port`, driving `queue` and reflecting
/// `state`. Blocks serving requests (run it on its own thread). Returns an error
/// only if the port can't be bound.
pub fn serve(port: u16, queue: ControlQueue, state: Arc<Mutex<SurfaceState>>) -> std::io::Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    eprintln!("microrack: control surface on http://<this-host>:{port}/");
    for stream in listener.incoming() {
        match stream {
            Ok(mut s) => {
                let _ = handle(&mut s, &queue, &state);
            }
            Err(e) => eprintln!("control surface: accept error: {e}"),
        }
    }
    Ok(())
}

/// Handle one connection: read the request line, route it, write a response.
fn handle(stream: &mut TcpStream, queue: &ControlQueue, state: &Arc<Mutex<SurfaceState>>) -> std::io::Result<()> {
    let mut buf = [0u8; 2048];
    let n = stream.read(&mut buf)?;
    let text = String::from_utf8_lossy(&buf[..n]);
    let line = text.lines().next().unwrap_or("");

    let (path, params) = match parse_target(line) {
        Some(t) => t,
        None => return respond(stream, 400, "text/plain", b"bad request"),
    };

    match path.as_str() {
        "/" | "/index.html" => respond(stream, 200, "text/html; charset=utf-8", PAGE.as_bytes()),
        "/state" => {
            let json = state.lock().map(|s| s.to_json()).unwrap_or_else(|_| "{}".into());
            respond(stream, 200, "application/json", json.as_bytes())
        }
        "/set" => {
            let p = params.iter().find(|(k, _)| k == "p").map(|(_, v)| v.as_str());
            let v = params.iter().find(|(k, _)| k == "v").map(|(_, v)| v.as_str());
            match (p, v) {
                (Some(p), Some(v)) => {
                    let ctrl = state.lock().ok().and_then(|mut s| apply_set(&mut s, p, v));
                    if let Some(c) = ctrl {
                        if let Ok(mut q) = queue.lock() {
                            q.push_back(c);
                        }
                        respond(stream, 200, "text/plain", b"ok")
                    } else {
                        respond(stream, 400, "text/plain", b"bad param")
                    }
                }
                _ => respond(stream, 400, "text/plain", b"missing p/v"),
            }
        }
        _ => respond(stream, 404, "text/plain", b"not found"),
    }
}

/// Write a minimal HTTP/1.1 response and close.
fn respond(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// The single-page control surface. Self-contained (inline CSS + JS); loads the
/// current values from `/state` and fires `/set` on every input.
const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1">
<title>microrack control surface</title>
<style>
  :root { color-scheme: dark; }
  * { box-sizing: border-box; }
  body { margin: 0; font-family: system-ui, sans-serif; background: #15171c; color: #e7e9ee;
         display: flex; flex-direction: column; align-items: center; padding: 1.2rem; }
  h1 { font-size: 1.1rem; font-weight: 600; letter-spacing: .04em; margin: .2rem 0 1.2rem; color: #9fd0ff; }
  .panel { width: 100%; max-width: 420px; display: flex; flex-direction: column; gap: 1.1rem; }
  .ctl { background: #1d2027; border: 1px solid #2b2f39; border-radius: 12px; padding: .9rem 1rem; }
  .ctl label { display: flex; justify-content: space-between; font-size: .85rem; margin-bottom: .55rem; color: #c3c7d1; }
  .ctl .val { font-variant-numeric: tabular-nums; color: #9fd0ff; }
  input[type=range] { width: 100%; accent-color: #4a9eff; height: 1.4rem; }
  select { width: 100%; padding: .5rem; background: #15171c; color: #e7e9ee;
           border: 1px solid #2b2f39; border-radius: 8px; font-size: 1rem; }
  footer { margin-top: 1.4rem; font-size: .72rem; color: #5b616e; text-align: center; }
</style>
</head>
<body>
  <h1>&#9834; microrack control surface</h1>
  <div class="panel">
    <div class="ctl">
      <label>Tempo <span class="val" id="tempo-v">—</span></label>
      <input type="range" id="tempo" min="0.5" max="20" step="0.1">
    </div>
    <div class="ctl">
      <label>Root</label>
      <select id="root"></select>
    </div>
    <div class="ctl">
      <label>Scale</label>
      <select id="scale"></select>
    </div>
    <div class="ctl">
      <label>Filter cutoff <span class="val" id="cutoff-v">—</span></label>
      <input type="range" id="cutoff" min="80" max="12000" step="10">
    </div>
    <div class="ctl">
      <label>Resonance <span class="val" id="resonance-v">—</span></label>
      <input type="range" id="resonance" min="0" max="0.99" step="0.01">
    </div>
  </div>
  <footer>changes apply live to the running engine</footer>
<script>
const ROOTS = ["C","C#","D","D#","E","F","F#","G","G#","A","A#","B"];
const SCALES = ["Chromatic","Major","Minor","Min Pent","Maj Pent"];
function opts(sel, arr) { arr.forEach((n,i)=>{ const o=document.createElement("option"); o.value=i; o.textContent=n; sel.appendChild(o); }); }
opts(document.getElementById("root"), ROOTS);
opts(document.getElementById("scale"), SCALES);

function set(p, v) { fetch(`/set?p=${p}&v=${encodeURIComponent(v)}`).catch(()=>{}); }
function fmtHz(v){ return (v>=1000? (v/1000).toFixed(1)+" kHz" : Math.round(v)+" Hz"); }
// The clock is a raw CV pulse: Hz is honest for the signal, BPM for the song
// (one pulse = one beat, so BPM = Hz * 60). Show both so either reading is handy.
function fmtTempo(v){ return (+v).toFixed(1)+" Hz · "+Math.round(v*60)+" BPM"; }

const tempo=document.getElementById("tempo"), cutoff=document.getElementById("cutoff"),
      reso=document.getElementById("resonance"), root=document.getElementById("root"), scale=document.getElementById("scale");
tempo.oninput = ()=>{ document.getElementById("tempo-v").textContent = fmtTempo(tempo.value); set("tempo", tempo.value); };
cutoff.oninput = ()=>{ document.getElementById("cutoff-v").textContent = fmtHz(+cutoff.value); set("cutoff", cutoff.value); };
reso.oninput = ()=>{ document.getElementById("resonance-v").textContent = (+reso.value).toFixed(2); set("resonance", reso.value); };
root.onchange = ()=> set("root", root.value);
scale.onchange = ()=> set("scale", scale.value);

fetch("/state").then(r=>r.json()).then(s=>{
  tempo.value=s.tempo; document.getElementById("tempo-v").textContent=fmtTempo(s.tempo);
  cutoff.value=s.cutoff; document.getElementById("cutoff-v").textContent=fmtHz(+s.cutoff);
  reso.value=s.resonance; document.getElementById("resonance-v").textContent=(+s.resonance).toFixed(2);
  root.value=s.root; scale.value=s.scale;
}).catch(()=>{});
</script>
</body>
</html>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_path_and_query() {
        let (path, params) = parse_target("GET /set?p=tempo&v=3.5 HTTP/1.1").unwrap();
        assert_eq!(path, "/set");
        assert_eq!(params, vec![("p".into(), "tempo".into()), ("v".into(), "3.5".into())]);

        let (path, params) = parse_target("GET / HTTP/1.1").unwrap();
        assert_eq!(path, "/");
        assert!(params.is_empty());

        assert!(parse_target("").is_none());
    }

    #[test]
    fn apply_set_clamps_and_maps() {
        let mut s = SurfaceState::from_controls(&GenerativeControls::default());

        assert_eq!(apply_set(&mut s, "tempo", "3.5"), Some(Control::Tempo(3.5)));
        assert_eq!(s.tempo, 3.5);
        // Clamp above the max.
        assert_eq!(apply_set(&mut s, "tempo", "999"), Some(Control::Tempo(30.0)));

        // Root wraps mod 12.
        assert_eq!(apply_set(&mut s, "root", "14"), Some(Control::Root(2)));
        // Scale clamps to the last valid index.
        assert_eq!(apply_set(&mut s, "scale", "99"), Some(Control::Scale(SCALES.len() - 1)));

        assert_eq!(apply_set(&mut s, "cutoff", "10"), Some(Control::Cutoff(20.0)));
        assert_eq!(apply_set(&mut s, "resonance", "5"), Some(Control::Resonance(0.99)));

        // Unknown param / unparseable value.
        assert_eq!(apply_set(&mut s, "bogus", "1"), None);
        assert_eq!(apply_set(&mut s, "tempo", "abc"), None);
    }

    #[test]
    fn state_json_has_every_field() {
        let s = SurfaceState::from_controls(&GenerativeControls::default());
        let j = s.to_json();
        for key in ["tempo", "root", "scale", "cutoff", "resonance"] {
            assert!(j.contains(key), "state json missing {key}: {j}");
        }
    }

    #[test]
    fn page_references_the_endpoints() {
        assert!(PAGE.contains("/state"));
        assert!(PAGE.contains("/set?p="));
    }

    #[test]
    fn tempo_readout_shows_both_hz_and_bpm() {
        // The surface displays the clock in both units (Hz for the CV signal,
        // BPM = Hz * 60 for the song) so either reading is at hand.
        assert!(PAGE.contains("fmtTempo"), "tempo formatter missing");
        assert!(PAGE.contains("BPM"), "page should show BPM");
        assert!(PAGE.contains("Hz"), "page should show Hz");
        assert!(PAGE.contains("*60"), "page should convert Hz to BPM");
    }
}
