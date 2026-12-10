//! The CPU topology and caches the guest is told about, shared by the ACPI (PPTT) and device-tree descriptions.
//! The values match the performance clusters of the Apple M2 Max in the default hardware profile.

/// Cores per cluster sharing one L2.
pub const CLUSTER_CPUS: u32 = 4;

pub struct Cache {
    pub size: u32,
    pub ways: u8,
    pub line: u16,
}

impl Cache {
    pub fn sets(&self) -> u32 {
        self.size / (self.ways as u32 * self.line as u32)
    }
}

pub const L1D: Cache = Cache { size: 128 << 10, ways: 8, line: 64 };
pub const L1I: Cache = Cache { size: 192 << 10, ways: 6, line: 64 };
pub const L2: Cache = Cache { size: 16 << 20, ways: 16, line: 128 };
