use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, Instant},
};

const TARGET: &str = "urn:schemas-upnp-org:device:ZonePlayer:1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// `host:port` of the player's UPnP endpoint.
    pub host: String,
    pub household: String,
}

/// SSDP search on every IPv4 interface. The OS default multicast route is often a
/// VPN or virtual switch, so a single socket would miss players.
pub fn discover(timeout: Duration) -> Vec<Found> {
    let interfaces: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() => Some(ip),
            _ => None,
        })
        .collect();
    let workers: Vec<_> = interfaces
        .into_iter()
        .map(|ip| std::thread::spawn(move || search(ip, timeout).unwrap_or_default()))
        .collect();
    let mut found = HashMap::new();
    for player in workers
        .into_iter()
        .flat_map(|w| w.join().unwrap_or_default())
    {
        found.insert(player.host.clone(), player);
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by(|a, b| a.host.cmp(&b.host));
    log::info!("discovery found {} players", found.len());
    found
}

fn search(interface: Ipv4Addr, timeout: Duration) -> std::io::Result<Vec<Found>> {
    let socket = UdpSocket::bind((interface, 0))?;
    socket.set_read_timeout(Some(Duration::from_millis(200)))?;
    let request = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {TARGET}\r\n\r\n"
    );
    let deadline = Instant::now() + timeout;
    let mut next_send = Instant::now();
    let mut found = Vec::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        // UDP is lossy; repeat the search while waiting.
        if Instant::now() >= next_send {
            socket.send_to(request.as_bytes(), "239.255.255.250:1900")?;
            next_send += Duration::from_millis(500);
        }
        if let Ok((len, from)) = socket.recv_from(&mut buf)
            && let Some(player) = parse(&String::from_utf8_lossy(&buf[..len]), from)
        {
            found.push(player);
        }
    }
    Ok(found)
}

fn parse(response: &str, from: SocketAddr) -> Option<Found> {
    let header = |name: &str| {
        response.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
        })
    };
    if header("ST")? != TARGET {
        return None;
    }
    let host = header("LOCATION")?
        .strip_prefix("http://")?
        .split('/')
        .next()?;
    // Only trust a device that describes itself, not one pointing us elsewhere.
    let addr: SocketAddr = host.parse().ok()?;
    (addr.ip() == from.ip()).then(|| Found {
        host: host.to_owned(),
        household: header("X-RINCON-HOUSEHOLD").unwrap_or_default().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESPONSE: &str = "HTTP/1.1 200 OK\r\nLOCATION: http://10.0.0.5:1400/xml/device_description.xml\r\nST: urn:schemas-upnp-org:device:ZonePlayer:1\r\nX-RINCON-HOUSEHOLD: Sonos_abc\r\n\r\n";

    #[test]
    fn parses_reply() {
        let found = parse(RESPONSE, "10.0.0.5:1900".parse().unwrap()).unwrap();
        assert_eq!(found.host, "10.0.0.5:1400");
        assert_eq!(found.household, "Sonos_abc");
    }

    #[test]
    fn rejects_reply_pointing_at_another_host() {
        assert_eq!(parse(RESPONSE, "10.0.0.9:1900".parse().unwrap()), None);
    }
}
