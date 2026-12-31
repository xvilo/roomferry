use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

/// `ROOMCAST_INSTANCE_PORT` lets a test copy run next to the user's own.
fn port() -> u16 {
    std::env::var("ROOMCAST_INSTANCE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(47_812)
}
const HELLO: &[u8] = b"roomcast-open\n";

/// Returns `false` if another instance runs, after asking it to show itself.
/// `on_open` is called when a later instance does the same to us.
pub fn claim(on_open: impl Fn() + Send + 'static) -> bool {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port())) else {
        // Some other program may own the port; only a Roomcast answers the greeting.
        return !greet().unwrap_or(false);
    };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut hello = [0; HELLO.len()];
            if stream.read_exact(&mut hello).is_ok() && hello == HELLO {
                let _ = stream.write_all(HELLO);
                on_open();
            }
        }
    });
    true
}

fn greet() -> std::io::Result<bool> {
    let mut stream = TcpStream::connect(("127.0.0.1", port()))?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.write_all(HELLO)?;
    let mut reply = [0; HELLO.len()];
    stream.read_exact(&mut reply)?;
    Ok(reply == HELLO)
}
