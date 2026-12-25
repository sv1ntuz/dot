//! DotFS: named files in one run of blocks each. Nothing live is ever overwritten:
//! data and a new directory go to free blocks, then one of two superblocks is written.
//! A cut at any point leaves either the old or the new state.

pub const BLOCK: usize = 4096;
const DIR_BLOCKS: u32 = 4;
const DIR: usize = DIR_BLOCKS as usize * BLOCK;
const ENTRY: usize = 64;
const NAME: usize = 48;
const MAGIC: &[u8; 8] = b"DOTFS001";

pub trait Disk {
    fn blocks(&self) -> u32;
    fn read(&mut self, n: u32, b: &mut [u8; BLOCK]) -> bool;
    fn write(&mut self, n: u32, b: &[u8; BLOCK]) -> bool;
    /// Everything written so far is on the medium.
    fn flush(&mut self) -> bool;
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Error {
    Io,
    Full,
    Name,
    Corrupt,
    NotMounted,
}

pub struct Fs {
    dir: [u8; DIR],
    new: [u8; DIR],
    buf: [u8; BLOCK],
    seq: u64,
    dir_at: u32,
}

fn crc_add(mut c: u32, data: &[u8]) -> u32 {
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = c >> 1 ^ (0xedb8_8320 & 0u32.wrapping_sub(c & 1));
        }
    }
    c
}

fn get(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn put(b: &mut [u8], at: usize, v: u32) {
    b[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn blocks_of(len: usize) -> u32 {
    len.div_ceil(BLOCK) as u32
}

impl Fs {
    pub const fn new() -> Self {
        Fs { dir: [0; DIR], new: [0; DIR], buf: [0; BLOCK], seq: 0, dir_at: 0 }
    }

    pub fn mounted(&self) -> bool {
        self.seq != 0
    }

    /// An empty file system. Only ever on request: it forgets what was there.
    pub fn format(&mut self, d: &mut dyn Disk) -> Result<(), Error> {
        self.seq = 0;
        self.buf.fill(0);
        if !d.write(0, &self.buf) || !d.write(1, &self.buf) {
            return Err(Error::Io);
        }
        self.new.fill(0);
        self.dir_at = 0;
        self.commit(d, 2)
    }

    pub fn mount(&mut self, d: &mut dyn Disk) -> Result<(), Error> {
        let mut found: [Option<(u64, u32, u32)>; 2] = [None; 2];
        for (i, f) in found.iter_mut().enumerate() {
            if !d.read(i as u32, &mut self.buf) {
                return Err(Error::Io);
            }
            let b = &self.buf;
            if &b[..8] == MAGIC && !crc_add(!0, &b[..24]) == get(b, 24) {
                let seq = get(b, 8) as u64 | (get(b, 12) as u64) << 32;
                *f = Some((seq, get(b, 16), get(b, 20)));
            }
        }
        found.sort_unstable_by_key(|f| core::cmp::Reverse(f.map_or(0, |f| f.0)));
        for (seq, at, crc) in found.into_iter().flatten() {
            if at < 2 || at as u64 + DIR_BLOCKS as u64 > d.blocks() as u64 {
                continue;
            }
            for i in 0..DIR_BLOCKS {
                if !d.read(at + i, &mut self.buf) {
                    return Err(Error::Io);
                }
                self.dir[i as usize * BLOCK..][..BLOCK].copy_from_slice(&self.buf);
            }
            if !crc_add(!0, &self.dir) == crc {
                (self.seq, self.dir_at) = (seq, at);
                return Ok(());
            }
        }
        self.seq = 0;
        Err(Error::Corrupt)
    }

    /// Write the directory in `new` and switch to it. `skip`: first block that may hold it.
    fn commit(&mut self, d: &mut dyn Disk, at: u32) -> Result<(), Error> {
        for i in 0..DIR_BLOCKS {
            self.buf.copy_from_slice(&self.new[i as usize * BLOCK..][..BLOCK]);
            if !d.write(at + i, &self.buf) {
                return Err(Error::Io);
            }
        }
        if !d.flush() {
            return Err(Error::Io);
        }
        let seq = self.seq + 1;
        self.buf.fill(0);
        self.buf[..8].copy_from_slice(MAGIC);
        put(&mut self.buf, 8, seq as u32);
        put(&mut self.buf, 12, (seq >> 32) as u32);
        put(&mut self.buf, 16, at);
        put(&mut self.buf, 20, !crc_add(!0, &self.new));
        let c = !crc_add(!0, &self.buf[..24]);
        put(&mut self.buf, 24, c);
        if !d.write((seq & 1) as u32, &self.buf) || !d.flush() {
            return Err(Error::Io);
        }
        self.dir.copy_from_slice(&self.new);
        (self.seq, self.dir_at) = (seq, at);
        Ok(())
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.dir.chunks_exact(ENTRY).position(|e| e[0] != 0 && e[..name.len()] == *name.as_bytes() && e[name.len()] == 0)
    }

    /// First run of `n` free blocks: not a live file, not the live directory, not `also`.
    fn alloc(&self, d: &dyn Disk, n: u32, also: (u32, u32)) -> Result<u32, Error> {
        self.search(d, 2, n, also)
    }

    fn search(&self, d: &dyn Disk, mut at: u32, n: u32, also: (u32, u32)) -> Result<u32, Error> {
        'search: loop {
            if at as u64 + n as u64 > d.blocks() as u64 {
                return Err(Error::Full);
            }
            let files = self.dir.chunks_exact(ENTRY).filter(|e| e[0] != 0).map(|e| (get(e, NAME), blocks_of(get(e, NAME + 4) as usize)));
            for (start, len) in files.chain([(self.dir_at, DIR_BLOCKS), also]) {
                if len > 0 && start < at + n.max(1) && at < start + len {
                    at = start + len;
                    continue 'search;
                }
            }
            return Ok(at);
        }
    }

    pub fn write(&mut self, d: &mut dyn Disk, name: &str, data: &[u8]) -> Result<(), Error> {
        if !self.mounted() {
            return Err(Error::NotMounted);
        }
        if name.is_empty() || name.len() >= NAME {
            return Err(Error::Name);
        }
        let slot = self.find(name).or_else(|| self.dir.chunks_exact(ENTRY).position(|e| e[0] == 0)).ok_or(Error::Full)?;
        let n = blocks_of(data.len());
        let at = self.alloc(d, n, (0, 0))?;
        let dir_at = self.alloc(d, DIR_BLOCKS, (at, n))?;
        // the sum is of what really went out, even if the source changes meanwhile
        let mut crc = !0;
        for (i, part) in data.chunks(BLOCK).enumerate() {
            self.buf.fill(0);
            self.buf[..part.len()].copy_from_slice(part);
            crc = crc_add(crc, &self.buf[..part.len()]);
            if !d.write(at + i as u32, &self.buf) {
                return Err(Error::Io);
            }
        }
        self.new.copy_from_slice(&self.dir);
        let e = &mut self.new[slot * ENTRY..][..ENTRY];
        e.fill(0);
        e[..name.len()].copy_from_slice(name.as_bytes());
        put(e, NAME, at);
        put(e, NAME + 4, data.len() as u32);
        put(e, NAME + 8, !crc);
        self.commit(d, dir_at)
    }

    pub fn remove(&mut self, d: &mut dyn Disk, name: &str) -> Result<(), Error> {
        if !self.mounted() {
            return Err(Error::NotMounted);
        }
        let Some(slot) = self.find(name) else { return Ok(()) };
        let dir_at = self.alloc(d, DIR_BLOCKS, (0, 0))?;
        self.new.copy_from_slice(&self.dir);
        self.new[slot * ENTRY..][..ENTRY].fill(0);
        self.commit(d, dir_at)
    }

    /// The whole file into `out`. `None`: no such file, or it does not fit.
    pub fn read(&mut self, d: &mut dyn Disk, name: &str, out: &mut [u8]) -> Result<Option<usize>, Error> {
        if !self.mounted() {
            return Err(Error::NotMounted);
        }
        let Some(slot) = self.find(name) else { return Ok(None) };
        let e = &self.dir[slot * ENTRY..][..ENTRY];
        let (at, len, sum) = (get(e, NAME), get(e, NAME + 4) as usize, get(e, NAME + 8));
        if len > out.len() {
            return Ok(None);
        }
        for (i, part) in out[..len].chunks_mut(BLOCK).enumerate() {
            if !d.read(at + i as u32, &mut self.buf) {
                return Err(Error::Io);
            }
            part.copy_from_slice(&self.buf[..part.len()]);
        }
        if !crc_add(!0, &out[..len]) != sum {
            return Err(Error::Corrupt);
        }
        Ok(Some(len))
    }

    /// Remove every file but these, in one step.
    pub fn clear(&mut self, d: &mut dyn Disk, keep: &[&str]) -> Result<(), Error> {
        if !self.mounted() {
            return Err(Error::NotMounted);
        }
        let dir_at = self.alloc(d, DIR_BLOCKS, (0, 0))?;
        self.new.copy_from_slice(&self.dir);
        for e in self.new.chunks_exact_mut(ENTRY) {
            if !keep.iter().any(|k| e[..k.len()] == *k.as_bytes() && e[k.len()] == 0) {
                e.fill(0);
            }
        }
        self.commit(d, dir_at)
    }

    /// Zeros over everything that is not a live file: what was removed cannot be read back.
    pub fn wipe(&mut self, d: &mut dyn Disk, step: &mut dyn FnMut(u32)) -> Result<(), Error> {
        self.buf.fill(0);
        let mut at = 2;
        while let Ok(n) = self.alloc_from(d, at) {
            step(n);
            if !d.write(n, &self.buf) {
                return Err(Error::Io);
            }
            at = n + 1;
        }
        if d.flush() { Ok(()) } else { Err(Error::Io) }
    }

    fn alloc_from(&self, d: &dyn Disk, at: u32) -> Result<u32, Error> {
        self.search(d, at, 1, (0, 0))
    }

    /// (files, bytes)
    pub fn usage(&self) -> (usize, usize) {
        self.dir.chunks_exact(ENTRY).filter(|e| e[0] != 0).fold((0, 0), |a, e| (a.0 + 1, a.1 + get(e, NAME + 4) as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem {
        b: Vec<[u8; BLOCK]>,
        /// writes left before the power goes
        left: usize,
    }
    impl Disk for Mem {
        fn blocks(&self) -> u32 {
            self.b.len() as u32
        }
        fn read(&mut self, n: u32, b: &mut [u8; BLOCK]) -> bool {
            *b = self.b[n as usize];
            true
        }
        fn write(&mut self, n: u32, b: &[u8; BLOCK]) -> bool {
            if self.left == 0 {
                return false;
            }
            self.left -= 1;
            self.b[n as usize] = *b;
            true
        }
        fn flush(&mut self) -> bool {
            self.left > 0
        }
    }

    fn check(fs: &mut Fs, d: &mut Mem, name: &str) -> Vec<u8> {
        let mut out = vec![0; 40000];
        let n = fs.read(d, name, &mut out).unwrap().unwrap();
        out.truncate(n);
        out
    }

    #[test]
    fn files_survive_and_space_is_reused() {
        let mut d = Mem { b: vec![[0; BLOCK]; 64], left: usize::MAX };
        let mut fs = Fs::new();
        assert_eq!(fs.mount(&mut d), Err(Error::Corrupt));
        fs.format(&mut d).unwrap();
        for k in 0..200u8 {
            fs.write(&mut d, "a", &vec![k; 100 + k as usize * 90]).unwrap();
            fs.write(&mut d, "b", &[k; 10]).unwrap();
        }
        let mut again = Fs::new();
        again.mount(&mut d).unwrap();
        assert_eq!(check(&mut again, &mut d, "a"), vec![199; 100 + 199 * 90]);
        assert_eq!(check(&mut again, &mut d, "b"), [199; 10]);
        again.remove(&mut d, "a").unwrap();
        assert_eq!(again.read(&mut d, "a", &mut [0; 1]), Ok(None));
        assert_eq!(again.usage(), (1, 10));
    }

    #[test]
    fn a_reset_leaves_nothing_behind() {
        let mut d = Mem { b: vec![[0; BLOCK]; 64], left: usize::MAX };
        let mut fs = Fs::new();
        fs.format(&mut d).unwrap();
        fs.write(&mut d, "system", &vec![7; 9000]).unwrap();
        for k in 0..9 {
            fs.write(&mut d, "secret", &vec![0xab; 5000 + k * 3000]).unwrap();
        }
        fs.clear(&mut d, &["system", "trial"]).unwrap();
        fs.wipe(&mut d, &mut |_| ()).unwrap();
        let mut again = Fs::new();
        again.mount(&mut d).unwrap();
        assert_eq!(again.usage(), (1, 9000));
        assert_eq!(check(&mut again, &mut d, "system"), vec![7; 9000]);
        assert!(!d.b.iter().any(|b| b.windows(4).any(|w| w == [0xab; 4] || w == b"secr")));
    }

    #[test]
    fn a_power_cut_at_any_write_keeps_old_or_new() {
        for cut in 0..20 {
            let mut d = Mem { b: vec![[0; BLOCK]; 64], left: usize::MAX };
            let mut fs = Fs::new();
            fs.format(&mut d).unwrap();
            fs.write(&mut d, "keep", b"kept").unwrap();
            fs.write(&mut d, "f", &[1; 9000]).unwrap();
            d.left = cut;
            let done = fs.write(&mut d, "f", &[2; 13000]).is_ok();
            d.left = usize::MAX;
            let mut after = Fs::new();
            after.mount(&mut d).unwrap();
            let f = check(&mut after, &mut d, "f");
            assert!(if done { f == [2; 13000] } else { f == [1; 9000] || f == [2; 13000] }, "cut {cut}");
            assert_eq!(check(&mut after, &mut d, "keep"), b"kept");
        }
    }
}
