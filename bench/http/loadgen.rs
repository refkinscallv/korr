//! A small HTTP load generator for bench/http/run.sh (std only, no crates).
//!
//! loadgen <host:port> <path> <total requests> <concurrent clients>
//!
//! Every request opens a new connection (`Connection: close`, as the Korr
//! server closes after each response) and counts as an error unless the
//! answer is `200`. Prints requests per second and latency percentiles.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() != 5 {
        eprintln!("usage: loadgen <host:port> <path> <total> <concurrency>");
        std::process::exit(2);
    }
    let addr = a[1].clone();
    let path = a[2].clone();
    let total: usize = a[3].parse().expect("total must be a number");
    let conc: usize = a[4].parse().expect("concurrency must be a number");
    let next = Arc::new(AtomicUsize::new(0));
    let errors = Arc::new(AtomicUsize::new(0));
    let t = Instant::now();
    let hs: Vec<_> = (0..conc).map(|_| {
        let (next, errors, addr, path) = (next.clone(), errors.clone(), addr.clone(), path.clone());
        std::thread::spawn(move || {
            let mut lat = Vec::new();
            while next.fetch_add(1, Ordering::Relaxed) < total {
                let s = Instant::now();
                let ok = (|| -> std::io::Result<bool> {
                    let mut c = TcpStream::connect(&addr)?;
                    write!(c, "GET {} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", path)?;
                    let mut buf = Vec::new();
                    c.read_to_end(&mut buf)?;
                    Ok(buf.starts_with(b"HTTP/1.1 200"))
                })().unwrap_or(false);
                if !ok { errors.fetch_add(1, Ordering::Relaxed); }
                lat.push(s.elapsed().as_secs_f64() * 1000.0);
            }
            lat
        })
    }).collect();
    let mut lat: Vec<f64> = hs.into_iter().flat_map(|h| h.join().unwrap()).collect();
    let dt = t.elapsed().as_secs_f64();
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| lat[((lat.len() as f64 - 1.0) * q) as usize];
    println!("{} req in {:.2}s = {:.0} req/s, p50 {:.2} ms, p99 {:.2} ms, errors {}", lat.len(), dt, lat.len() as f64 / dt, p(0.5), p(0.99), errors.load(Ordering::Relaxed));
}
