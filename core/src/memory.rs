//! Flat guest physical memory. Paging comes in Milestone 3.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    pub addr: u64,
}

pub struct Memory {
    bytes: Vec<u8>,
}

impl Memory {
    pub fn new(size: usize) -> Self {
        Memory { bytes: vec![0; size] }
    }

    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.bytes.as_mut_ptr()
    }

    pub fn load(&mut self, addr: u64, data: &[u8]) -> Result<(), Fault> {
        let a = self.range(addr, data.len())?;
        self.bytes[a..a + data.len()].copy_from_slice(data);
        Ok(())
    }

    pub fn slice(&self, addr: u64, len: usize) -> Result<&[u8], Fault> {
        let a = self.range(addr, len)?;
        Ok(&self.bytes[a..a + len])
    }

    #[inline]
    fn range(&self, addr: u64, len: usize) -> Result<usize, Fault> {
        let a = addr as usize;
        if addr > usize::MAX as u64 || a.checked_add(len).map_or(true, |e| e > self.bytes.len()) {
            Err(Fault { addr })
        } else {
            Ok(a)
        }
    }

    /// Read `size` bytes (1, 2, 4 or 8), little-endian, zero-extended.
    #[inline]
    pub fn read(&self, addr: u64, size: u8) -> Result<u64, Fault> {
        let a = self.range(addr, size as usize)?;
        let b = &self.bytes[a..a + size as usize];
        Ok(match size {
            1 => b[0] as u64,
            2 => u16::from_le_bytes([b[0], b[1]]) as u64,
            4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64,
            _ => u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
        })
    }

    #[inline]
    pub fn write(&mut self, addr: u64, size: u8, val: u64) -> Result<(), Fault> {
        let a = self.range(addr, size as usize)?;
        let le = val.to_le_bytes();
        self.bytes[a..a + size as usize].copy_from_slice(&le[..size as usize]);
        Ok(())
    }
}
