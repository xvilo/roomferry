use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::{Duration, Instant},
};

/// What a later instance can ask of the running one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Open,
    Quit,
}

const LENGTH: usize = 15;

impl Request {
    const fn message(self) -> &'static [u8; LENGTH] {
        match self {
            Self::Open => b"roomferry-open\n",
            Self::Quit => b"roomferry-quit\n",
        }
    }
}

/// `ROOMFERRY_INSTANCE_PORT` lets a test copy run next to the user's own.
fn default_port() -> u16 {
    std::env::var("ROOMFERRY_INSTANCE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(47_812)
}

/// Returns `false` if another instance runs, after sending it `request`.
/// `on_request` is called when a later instance does the same to us.
pub fn claim(request: Option<Request>, on_request: impl Fn(Request) + Send + 'static) -> bool {
    claim_port(default_port(), request, on_request)
}

fn claim_port(
    port: u16,
    request: Option<Request>,
    on_request: impl Fn(Request) + Send + 'static,
) -> bool {
    let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
        // Some other program may own the port; only a RoomFerry answers the greeting.
        return match request {
            Some(request) => !send(port, request).unwrap_or(false),
            None => false,
        };
    };
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let mut message = [0; LENGTH];
            if stream.read_exact(&mut message).is_err() {
                continue;
            }
            for request in [Request::Open, Request::Quit] {
                if message == *request.message() {
                    let _ = stream.write_all(&message);
                    on_request(request);
                }
            }
        }
    });
    true
}

/// Ask a running instance to quit and wait until it has.
pub fn quit_running() {
    let port = default_port();
    if !send(port, Request::Quit).unwrap_or(false) {
        return;
    }
    // It first stops Sonos and unmutes the computer. The port is free once it is gone.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && TcpListener::bind(("127.0.0.1", port)).is_err() {
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn send(port: u16, request: Request) -> std::io::Result<bool> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    // Windows only lets the program the user just started take the focus. Pass that on.
    #[cfg(windows)]
    if request == Request::Open {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        // SAFETY: a plain call without pointers.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
    stream.write_all(request.message())?;
    let mut reply = [0; LENGTH];
    stream.read_exact(&mut reply)?;
    Ok(reply == *request.message())
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    #[test]
    fn a_second_copy_passes_its_request_to_the_first() {
        let port = free_port();
        let (requests, received) = mpsc::channel();
        assert!(claim_port(port, None, move |request| {
            let _ = requests.send(request);
        }));

        assert!(!claim_port(port, Some(Request::Open), |_| {}));
        assert!(!claim_port(port, Some(Request::Quit), |_| {}));

        let wait = Duration::from_secs(2);
        assert_eq!(received.recv_timeout(wait), Ok(Request::Open));
        assert_eq!(received.recv_timeout(wait), Ok(Request::Quit));
    }

    #[test]
    fn another_program_on_the_port_does_not_count_as_a_running_copy() {
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = other.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in other.incoming().flatten() {
                drop(stream);
            }
        });
        assert!(claim_port(port, Some(Request::Open), |_| {}));
    }
}
