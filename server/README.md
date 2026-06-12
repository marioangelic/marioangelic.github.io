# web-server

A small multithreaded static-file web server written in Rust, using only the
standard library — no external crates.

It can be used to preview this GitHub Pages site (or any directory of static
files) locally.

## Features

- Serves `GET` and `HEAD` requests for static files
- Directory requests resolve to `index.html` or `index.md`
- Correct `Content-Type` for common file extensions
- Percent-decoding of request paths with path-traversal protection
  (`..` and encoded variants are rejected)
- Fixed-size thread pool (8 workers) with graceful shutdown
- Per-request access logging to stdout

## Usage

```sh
cd server
cargo run --release -- [ROOT_DIR] [PORT]
```

Both arguments are optional. By default it serves the current directory on
port 8080. To serve this repository's site root:

```sh
cargo run --release -- .. 8080
```

Then open <http://localhost:8080/>.

## Build

```sh
cargo build --release
```

The binary is produced at `target/release/web-server`.
