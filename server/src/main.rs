//! A small multithreaded static-file web server using only the Rust
//! standard library.
//!
//! Usage:
//!     web-server [ROOT_DIR] [PORT]
//!
//! Defaults to serving the current directory on port 8080.

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

const NUM_WORKERS: usize = 8;

fn main() {
    let mut args = env::args().skip(1);
    let root = args.next().unwrap_or_else(|| ".".to_string());
    let port: u16 = args
        .next()
        .map(|p| p.parse().expect("PORT must be a number between 1 and 65535"))
        .unwrap_or(8080);

    let root = fs::canonicalize(&root)
        .unwrap_or_else(|e| panic!("cannot open root directory {root:?}: {e}"));
    let addr = format!("0.0.0.0:{port}");
    let listener = TcpListener::bind(&addr)
        .unwrap_or_else(|e| panic!("cannot bind to {addr}: {e}"));

    println!("Serving {} on http://{addr}", root.display());

    let pool = ThreadPool::new(NUM_WORKERS);
    let root = Arc::new(root);

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let root = Arc::clone(&root);
                pool.execute(move || {
                    if let Err(e) = handle_connection(stream, &root) {
                        eprintln!("connection error: {e}");
                    }
                });
            }
            Err(e) => eprintln!("failed to accept connection: {e}"),
        }
    }
}

fn handle_connection(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;

    // Drain the remaining headers so clients see a clean connection close.
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        line.clear();
    }

    let mut parts = request_line.split_whitespace();
    let (method, target) = match (parts.next(), parts.next()) {
        (Some(m), Some(t)) => (m, t),
        _ => return respond(&mut stream, 400, "Bad Request", b"Bad Request", "text/plain"),
    };

    if method != "GET" && method != "HEAD" {
        return respond(
            &mut stream,
            405,
            "Method Not Allowed",
            b"Method Not Allowed",
            "text/plain",
        );
    }

    let path = target.split(['?', '#']).next().unwrap_or("/");
    let body = match resolve(root, path) {
        Some(file) => fs::read(&file).ok().map(|b| (b, mime_type(&file))),
        None => None,
    };

    match body {
        Some((bytes, mime)) => {
            let payload = if method == "HEAD" { &[][..] } else { &bytes[..] };
            log(&stream, method, path, 200);
            respond_with_length(&mut stream, 200, "OK", payload, bytes.len(), mime)
        }
        None => {
            log(&stream, method, path, 404);
            respond(&mut stream, 404, "Not Found", b"404 Not Found", "text/plain")
        }
    }
}

/// Map a request path to a file under `root`, rejecting anything that
/// escapes the root (e.g. `..` traversal) and resolving directory
/// requests to their `index.html` or `index.md`.
fn resolve(root: &Path, request_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(request_path.trim_start_matches('/'));
    if decoded.contains('\0') {
        return None;
    }

    let mut path = root.to_path_buf();
    for part in decoded.split('/') {
        match part {
            "" | "." => continue,
            ".." => return None,
            _ => path.push(part),
        }
    }

    let path = fs::canonicalize(&path).ok()?;
    if !path.starts_with(root) {
        return None;
    }

    if path.is_dir() {
        for index in ["index.html", "index.md"] {
            let candidate = path.join(index);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        return None;
    }

    path.is_file().then_some(path)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Some(hex) = s.get(i + 1..i + 3) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn mime_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "yml" | "yaml" => "application/yaml",
        "txt" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

fn respond(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    body: &[u8],
    mime: &str,
) -> std::io::Result<()> {
    respond_with_length(stream, code, reason, body, body.len(), mime)
}

fn respond_with_length(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    body: &[u8],
    length: usize,
    mime: &str,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: {mime}\r\n\
         Content-Length: {length}\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn log(stream: &TcpStream, method: &str, path: &str, status: u16) {
    let peer = stream
        .peer_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| "-".to_string());
    println!("{peer} \"{method} {path}\" {status}");
}

/// A fixed-size thread pool, in the style of the one from The Rust
/// Programming Language book (ch. 21).
struct ThreadPool {
    workers: Vec<thread::JoinHandle<()>>,
    sender: Option<mpsc::Sender<Box<dyn FnOnce() + Send + 'static>>>,
}

impl ThreadPool {
    fn new(size: usize) -> ThreadPool {
        assert!(size > 0);
        let (sender, receiver) = mpsc::channel::<Box<dyn FnOnce() + Send + 'static>>();
        let receiver = Arc::new(Mutex::new(receiver));

        let workers = (0..size)
            .map(|_| {
                let receiver = Arc::clone(&receiver);
                thread::spawn(move || loop {
                    let job = receiver.lock().unwrap().recv();
                    match job {
                        Ok(job) => job(),
                        Err(_) => break, // sender dropped: shut down
                    }
                })
            })
            .collect();

        ThreadPool {
            workers,
            sender: Some(sender),
        }
    }

    fn execute<F: FnOnce() + Send + 'static>(&self, f: F) {
        self.sender
            .as_ref()
            .expect("pool is shut down")
            .send(Box::new(f))
            .expect("all workers have exited");
    }
}

impl Drop for ThreadPool {
    fn drop(&mut self) {
        drop(self.sender.take());
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
