//! Prints rooms and groups on this network. Read-only.
use roomferry_sonos::{Backend, LocalBackend};

fn main() {
    match LocalBackend::new(Vec::new()).groups() {
        Ok(groups) => groups.iter().for_each(|g| {
            println!(
                "{} | volume {:?} muted {} {:?}",
                g.name(),
                g.volume,
                g.muted,
                g.state
            )
        }),
        Err(e) => eprintln!("{e}"),
    }
}
