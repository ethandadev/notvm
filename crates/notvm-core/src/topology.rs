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

/// Processors per value of MPIDR affinity level 1. A GICv3 software generated interrupt names its targets in one
/// group by a 16-bit list of their affinity level 0, so level 0 stays below 16.
const AFF0_CPUS: u32 = 16;

/// The affinity of processor `cpu`, as in MPIDR_EL1, the MADT, the device tree and PSCI's target argument.
pub fn mpidr(cpu: u32) -> u64 {
    u64::from(cpu / AFF0_CPUS) << 8 | u64::from(cpu % AFF0_CPUS)
}

/// The processor with the affinity `mpidr`. `None` if no processor's is written that way: affinity levels 2 and 3
/// are not used, and the bits that are not affinity must be zero.
pub fn cpu_of_mpidr(mpidr: u64) -> Option<u32> {
    let (aff1, aff0) = (mpidr >> 8, mpidr & 0xff);
    (aff1 <= 0xff && aff0 < u64::from(AFF0_CPUS)).then(|| aff1 as u32 * AFF0_CPUS + aff0 as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affinity_has_sixteen_processors_per_level_one_group() {
        assert_eq!([0, 1, 15, 16, 17, 31, 32, 63].map(mpidr), [0, 1, 15, 0x100, 0x101, 0x10f, 0x200, 0x30f]);
        for cpu in 0..256 {
            assert_eq!(cpu_of_mpidr(mpidr(cpu)), Some(cpu));
        }
    }

    #[test]
    fn an_affinity_no_processor_has_is_refused() {
        // Level 0 past the group, level 2, level 3, and bit 31 of MPIDR_EL1, which is not affinity.
        for bad in [16, 0xff, 0x1_0000, 1 << 32, 1 << 31, u64::MAX] {
            assert_eq!(cpu_of_mpidr(bad), None, "{bad:#x}");
        }
    }
}
