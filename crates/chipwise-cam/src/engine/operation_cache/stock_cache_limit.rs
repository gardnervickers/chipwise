const MIB: u64 = 1024 * 1024;
pub(super) const FLOOR_BYTES: u64 = 512 * MIB;
pub(super) const CEILING_BYTES: u64 = 4096 * MIB;

pub(super) fn max_bytes() -> u64 {
    let override_mb = std::env::var("CHIPWISE_STOCK_CACHE_MB").ok();
    let bytes = cache_limit(available_memory, override_mb.as_deref());
    if crate::timing::enabled() {
        eprintln!("chipwise-cam timing: stock replay cache cap {bytes} bytes");
    }
    bytes
}

fn cache_limit(available: impl FnOnce() -> Option<u64>, override_mb: Option<&str>) -> u64 {
    override_mb
        .and_then(|value| value.trim().parse::<u64>().ok())
        .and_then(|mib| mib.checked_mul(MIB))
        .unwrap_or_else(|| {
            available().map_or(FLOOR_BYTES, |bytes| {
                (bytes / 4).clamp(FLOOR_BYTES, CEILING_BYTES)
            })
        })
}

#[cfg(target_os = "linux")]
fn available_memory() -> Option<u64> {
    linux_available_memory(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(any(target_os = "linux", test))]
fn linux_available_memory(meminfo: &str) -> Option<u64> {
    let mut fields = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?
        .split_whitespace();
    let kib = fields.next()?.parse::<u64>().ok()?;
    if fields.next()? != "kB" {
        return None;
    }
    kib.checked_mul(1024)
}

#[cfg(target_os = "macos")]
fn available_memory() -> Option<u64> {
    let output = std::process::Command::new("/usr/bin/vm_stat")
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    macos_available_memory(std::str::from_utf8(&output.stdout).ok()?)
}

#[cfg(any(target_os = "macos", test))]
fn macos_available_memory(vm_stat: &str) -> Option<u64> {
    let (header, stats) = vm_stat.split_once('\n')?;
    let page_size = header
        .split_once("(page size of ")?
        .1
        .strip_suffix(" bytes)")?
        .parse::<u64>()
        .ok()?;
    let pages = |field| -> Option<u64> {
        stats
            .lines()
            .find_map(|line| line.strip_prefix(field))?
            .trim()
            .strip_suffix('.')?
            .parse()
            .ok()
    };
    // vm_stat prints free pages with speculative pages already subtracted.
    pages("Pages free:")?
        .checked_add(pages("Pages speculative:")?)?
        .checked_add(pages("Pages inactive:")?)?
        .checked_mul(page_size)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn available_memory() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_cache_limit_uses_a_quarter_of_available_memory_within_bounds() {
        assert_eq!(cache_limit(|| Some(1024 * MIB), None), FLOOR_BYTES);
        assert_eq!(cache_limit(|| Some(5120 * MIB), None), 1280 * MIB);
        assert_eq!(cache_limit(|| Some(32768 * MIB), None), CEILING_BYTES);
    }

    #[test]
    fn stock_cache_limit_falls_back_to_the_floor_without_memory_data() {
        assert_eq!(cache_limit(|| None, None), FLOOR_BYTES);
    }

    #[test]
    fn stock_cache_limit_allows_explicit_mib_overrides() {
        let unused = || panic!("an explicit override should skip the memory probe");
        assert_eq!(cache_limit(unused, Some("300")), 300 * MIB);
        assert_eq!(cache_limit(unused, Some("5000")), 5000 * MIB);
        assert_eq!(cache_limit(unused, Some("0")), 0);
        for invalid in ["", "-1", "512.5", "18446744073709551615"] {
            assert_eq!(cache_limit(|| Some(8192 * MIB), Some(invalid)), 2048 * MIB);
        }
    }

    #[test]
    fn linux_memory_reader_uses_mem_available_in_kib() {
        let meminfo = "MemTotal: 8192000 kB\nMemFree: 1024 kB\nMemAvailable: 4096 kB\n";
        assert_eq!(linux_available_memory(meminfo), Some(4 * MIB));
        assert_eq!(linux_available_memory("MemFree: 1024 kB\n"), None);
    }

    #[test]
    fn macos_memory_reader_uses_reported_page_size_and_reclaimable_pages() {
        let vm_stat = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
                       Pages free: 10.\nPages active: 50.\n\
                       Pages inactive: 20.\nPages speculative: 2.\n";
        assert_eq!(macos_available_memory(vm_stat), Some(512 * 1024));
        assert_eq!(macos_available_memory(""), None);
    }
}
