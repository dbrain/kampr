//! One file or directory on its way from one machine to another (docs/28 §"Copying files"): read
//! as a sealed tar, and put in place only once all of it has arrived and its hash agrees. The node
//! and `kampr mcp` are each one end of a copy, and this is what both of them run.

mod fault;
mod landing;
mod pack;
mod place;
mod seal;
mod settle;
mod stage;
mod unpack;
mod walk;

pub use fault::Fault;
pub use landing::{Landed, Landing};
pub use pack::pack;
pub use place::{Source, Target, Wanted, absolute, last_name, source, target};
pub use stage::is_stage;

/// What a copy is handed along in, which is what a mesh link carries in one frame.
pub const CHUNK: usize = 64 * 1024;

/// The most entries one copy carries: each costs a stat before anything is asked of the operator,
/// and a tree past this is somebody's whole home or a mistake.
pub const MOST_ENTRIES: u64 = 500_000;

/// `12.4 MB`, as a person reads a size.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut amount = bytes as f64 / 1000.0;
    let mut unit = 0;
    while amount >= 999.95 && unit + 1 < UNITS.len() {
        amount /= 1000.0;
        unit += 1;
    }
    format!("{amount:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn a_size_is_read_in_the_largest_unit_that_fits() {
        for (bytes, said) in [
            (0, "0 bytes"),
            (999, "999 bytes"),
            (1000, "1.0 KB"),
            (12_400_000, "12.4 MB"),
            (999_960_000, "1.0 GB"),
        ] {
            assert_eq!(size(bytes), said);
        }
    }
}
