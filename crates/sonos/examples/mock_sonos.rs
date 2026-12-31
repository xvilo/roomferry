//! Runs a fake household and prints the setting that points Roomcast at it.
use std::{sync::atomic::Ordering, time::Duration};

fn main() -> std::io::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let household = roomcast_sonos::mock::MockHousehold::start(&[
        "Living Room",
        "Kitchen",
        "Bedroom",
        "Office",
    ])?;
    println!("ROOMCAST_PLAYERS={}", household.hosts().join(","));
    loop {
        std::thread::sleep(Duration::from_secs(2));
        println!(
            "received {} bytes, peak {}",
            household.received.load(Ordering::Relaxed),
            household.peak.swap(0, Ordering::Relaxed)
        );
    }
}
