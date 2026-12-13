//! Socket-level smoke test for the web control surface: start `serve` on a real
//! port, make HTTP requests, and check routing + that `/set` enqueues a Control.
//! Only built with `--features web`.
#![cfg(feature = "web")]

use microrack_app::web::{serve, SurfaceState};
use microrack_app::{new_control_queue, Control, GenerativeControls};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Grab an ephemeral free port (tiny race between drop and re-bind, fine locally).
fn free_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let p = l.local_addr().unwrap().port();
    drop(l);
    p
}

/// One request per connection (the server sends `Connection: close`).
fn request(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").as_bytes())
        .unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    buf
}

#[test]
fn surface_serves_page_state_and_enqueues_sets() {
    let queue = new_control_queue();
    let state = Arc::new(Mutex::new(SurfaceState::from_controls(
        &GenerativeControls::default(),
    )));
    let port = free_port();
    {
        let q = queue.clone();
        std::thread::spawn(move || {
            let _ = serve(port, q, state);
        });
    }
    // Wait for the listener to come up.
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    // The page.
    let root = request(port, "/");
    assert!(root.contains("200 OK"), "root status: {root}");
    assert!(root.contains("control surface"));

    // Current state as JSON.
    let state_resp = request(port, "/state");
    assert!(state_resp.contains("200 OK"));
    assert!(state_resp.contains("\"tempo\""), "state body: {state_resp}");

    // A valid set enqueues the mapped Control.
    let set_resp = request(port, "/set?p=tempo&v=7.5");
    assert!(set_resp.contains("200 OK"));
    assert_eq!(queue.lock().unwrap().pop_front(), Some(Control::Tempo(7.5)));

    // Root wraps; scale clamps.
    let _ = request(port, "/set?p=root&v=13");
    assert_eq!(queue.lock().unwrap().pop_front(), Some(Control::Root(1)));

    // A bad param is rejected and enqueues nothing.
    let bad = request(port, "/set?p=bogus&v=1");
    assert!(bad.contains("400"), "bad-param status: {bad}");
    assert!(queue.lock().unwrap().is_empty());

    // Unknown path 404s.
    assert!(request(port, "/nope").contains("404"));
}
