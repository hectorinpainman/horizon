//! Guest physical memory, flat for now (paging comes in Milestone 3).
//!
//! Memory can own its bytes or view a region of a WebAssembly memory (used
//! by tests that run JIT blocks). It also keeps a table with one byte per
//! 4 KB page: non-zero means translated code lives there, so a write to that
//! page bumps `code_gen` and the JIT cache is flushed.

pub const PAGE_SHIFT: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fault {
    pub addr: u64,
}

pub struct Memory {
    ptr: *mut u8,
    len: usize,
    pages: *mut u8,
    npages: usize,
    pub code_gen: u64,
    _own: Option<(Vec<u8>, Vec<u8>)>,
}

impl Memory {
    pub fn new(size: usize) -> Self {
        let npages = (size >> PAGE_SHIFT) + 1;
        let mut bytes = vec![0u8; size];
        let mut pages = vec![0u8; npages];
        let (ptr, pp) = (bytes.as_mut_ptr(), pages.as_mut_ptr());
        Memory { ptr, len: size, pages: pp, npages, code_gen: 0, _own: Some((bytes, pages)) }
    }

    /// View existing memory.
    ///
    /// # Safety
    /// `ptr` must be valid for `len` bytes and `pages` for `(len >> 12) + 1`
    /// bytes for as long as this value lives, and must not move.
    pub unsafe fn from_raw(ptr: *mut u8, len: usize, pages: *mut u8) -> Self {
        Memory { ptr, len, pages, npages: (len >> PAGE_SHIFT) + 1, code_gen: 0, _own: None }
    }

    pub fn size(&self) -> usize {
        self.len
    }
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.ptr
    }
    pub fn pages_ptr(&mut self) -> *mut u8 {
        self.pages
    }
    #[inline]
    fn bytes(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
    #[inline]
    fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
    #[inline]
    fn pages_mut(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.pages, self.npages) }
    }

    /// Mark pages `[addr, addr+len)` as holding translated code.
    pub fn mark_code(&mut self, addr: u64, len: usize) {
        let (a, b) = ((addr >> PAGE_SHIFT) as usize, ((addr + len as u64) >> PAGE_SHIFT) as usize);
        for p in a..=b.min(self.npages - 1) {
            self.pages_mut()[p] = 1;
        }
    }

    #[inline]
    fn touch(&mut self, a: usize, len: usize) {
        let (p0, p1) = (a >> PAGE_SHIFT, (a + len - 1) >> PAGE_SHIFT);
        let pg = self.pages_mut();
        if pg[p0] | pg[p1] != 0 {
            pg[p0] = 0;
            pg[p1] = 0;
            self.code_gen += 1;
        }
    }

    pub fn load(&mut self, addr: u64, data: &[u8]) -> Result<(), Fault> {
        let a = self.range(addr, data.len())?;
        if !data.is_empty() {
            self.touch(a, data.len());
        }
        self.bytes_mut()[a..a + data.len()].copy_from_slice(data);
        Ok(())
    }

    pub fn slice(&self, addr: u64, len: usize) -> Result<&[u8], Fault> {
        let a = self.range(addr, len)?;
        Ok(&self.bytes()[a..a + len])
    }

    #[inline]
    fn range(&self, addr: u64, len: usize) -> Result<usize, Fault> {
        let a = addr as usize;
        if addr > usize::MAX as u64 || a.checked_add(len).map_or(true, |e| e > self.len) {
            Err(Fault { addr })
        } else {
            Ok(a)
        }
    }

    /// Read `size` bytes (1, 2, 4 or 8), little-endian, zero-extended.
    #[inline]
    pub fn read(&self, addr: u64, size: u8) -> Result<u64, Fault> {
        let a = self.range(addr, size as usize)?;
        let b = &self.bytes()[a..a + size as usize];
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
        self.touch(a, size as usize);
        let le = val.to_le_bytes();
        self.bytes_mut()[a..a + size as usize].copy_from_slice(&le[..size as usize]);
        Ok(())
    }
}
