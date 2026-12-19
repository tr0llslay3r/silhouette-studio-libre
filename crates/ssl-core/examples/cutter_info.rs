//! Lists attached cutters with firmware, status and tools. Queries only:
//! nothing moves.
use ssl_core::device::{Cutter, find_cutters, usb::Link};

fn main() {
    let cutters = find_cutters();
    if cutters.is_empty() {
        println!("no cutter found");
    }
    for info in cutters {
        println!(
            "{} at {} (serial {:?})",
            info.name(),
            info.path.display(),
            info.serial
        );
        match Cutter::open(&info) {
            Ok(mut cutter) => {
                println!("  firmware: {:?}", cutter.version());
                println!("  status:   {:?}", cutter.status());
                println!("  tools:    {:?}", cutter.tools());
            }
            Err(e) => println!("  can't open: {e}"),
        }
    }
}
