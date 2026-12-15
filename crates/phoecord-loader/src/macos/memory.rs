//! This process's memory on macOS (P.89): reads that fail instead of faulting, as
//! `ReadProcessMemory` on Windows and `process_vm_readv` on Linux.
//!
//! `mach_vm_read_overwrite` on our own task copies through the kernel, which checks the source
//! against the task's map and answers `KERN_INVALID_ADDRESS` (or `KERN_PROTECTION_FAILURE`)
//! instead of raising `SIGBUS`: a wrong offset is a refused read, not a crash.

use super::mach;

/// Reads of this process's memory that fail instead of faulting.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessMemory;

impl ProcessMemory {
    /// Fills `buf` from `addr`; `false` when any byte of the range is not readable.
    pub fn read(self, addr: usize, buf: &mut [u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        if addr == 0 {
            return false;
        }
        let mut done: mach::mach_vm_size_t = 0;
        // SAFETY: the destination is `buf`, valid for writes of `buf.len()` bytes for the whole
        // call; the source is only read by the kernel, which checks it against our own map.
        let kr = unsafe {
            mach::mach_vm_read_overwrite(
                mach::task(),
                addr as u64,
                buf.len() as u64,
                buf.as_mut_ptr() as u64,
                &mut done,
            )
        };
        kr == mach::KERN_SUCCESS && done == buf.len() as u64
    }

    /// One little-endian word at `addr`.
    pub fn word(self, addr: usize) -> Option<usize> {
        let mut b = [0u8; 8];
        self.read(addr, &mut b)
            .then(|| u64::from_le_bytes(b) as usize)
    }
}

#[cfg(feature = "dll")]
impl crate::hooks::abi::Memory for ProcessMemory {
    fn read(&self, addr: usize, buf: &mut [u8]) -> bool {
        ProcessMemory::read(*self, addr, buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_its_own_memory_and_refuses_unmapped_addresses() {
        let value = 0x1122_3344_5566_7788u64;
        let addr = std::ptr::from_ref(&value) as usize;
        assert_eq!(ProcessMemory.word(addr), Some(value as usize));
        assert_eq!(ProcessMemory.word(0), None);
        // The first page is never mapped on macOS (`__PAGEZERO` covers the low 4 GB).
        assert_eq!(ProcessMemory.word(0x1000), None);
    }
}
