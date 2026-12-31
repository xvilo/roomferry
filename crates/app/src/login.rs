use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Port that docs/callback.html forwards the browser to.
const PORT: u16 = 47_811;

/// Waits on loopback for the browser to come back from Sonos. Dropping it stops waiting.
pub struct CallbackListener(Arc<AtomicBool>);

impl CallbackListener {
    pub fn start(on_callback: impl Fn(String) + Send + 'static) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", PORT))?;
        listener.set_nonblocking(true)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                let Ok((stream, _)) = listener.accept() else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut reader = BufReader::new(stream).take(16 * 1024);
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    continue;
                }
                let target = line.split_whitespace().nth(1).unwrap_or("").to_owned();
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let page = "<!doctype html><meta charset=utf-8><title>RoomFerry</title><p style='font:16px system-ui;margin:3em'>You can close this tab and return to RoomFerry.";
                let _ = write!(
                    reader.into_inner().get_mut(),
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
                    page.len()
                );
                if target.starts_with("/callback?") {
                    on_callback(target);
                }
            }
        });
        Ok(Self(stop))
    }
}

impl Drop for CallbackListener {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
