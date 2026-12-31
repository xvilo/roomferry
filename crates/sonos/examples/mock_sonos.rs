//! Runs a fake household and prints the setting that points RoomFerry at it.
//! Set `MOCK_LOCKED` to make it refuse local control.
use std::{sync::atomic::Ordering, time::Duration};

fn main() -> std::io::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let household = roomferry_sonos::mock::MockHousehold::start(&[
        "Living Room",
        "Kitchen",
        "Bedroom",
        "Office",
    ])?;
    let locked = std::env::var_os("MOCK_LOCKED").is_some();
    household.locked.store(locked, Ordering::Relaxed);
    println!("ROOMFERRY_PLAYERS={}", household.hosts().join(","));
    loop {
        std::thread::sleep(Duration::from_secs(2));
        println!(
            "received {} bytes, peak {}",
            household.received.load(Ordering::Relaxed),
            household.peak.swap(0, Ordering::Relaxed)
        );
    }
}
