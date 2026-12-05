//! Level 3 audio: the host mixer behind waveOut and DirectSound.
//!
//! Programs write PCM buffers to streams; each stream is converted to
//! 44.1 kHz stereo 16-bit when written. As (virtual or host) time passes the
//! streams are consumed and mixed into one output ring, which the page
//! plays with Web Audio. A buffer is "done" once its last frame was mixed.

use std::collections::{BTreeMap, VecDeque};

pub const RATE: u64 = 44_100;
/// Output kept for the page at most (frames); older audio is dropped.
const RING_MAX: usize = RATE as usize;

#[derive(Default)]
pub struct Stream {
    rate: u32,
    channels: u16,
    bits: u16,
    gain: i32, // 16.16
    queue: VecDeque<[i16; 2]>,
    buffers: VecDeque<(u64, u64)>, // tag, end (in written frames)
    written: u64,
    consumed: u64,
    /// resampling phase carried between buffers
    phase: u64,
    pub closed: bool,
}

#[derive(Default)]
pub struct Audio {
    streams: BTreeMap<u32, Stream>,
    next: u32,
    mixed_until: u64,
    pub ring: VecDeque<[i16; 2]>,
}

pub fn frame_at(ns: u64) -> u64 {
    (ns as u128 * RATE as u128 / 1_000_000_000) as u64
}

impl Audio {
    pub fn open(&mut self, rate: u32, channels: u16, bits: u16) -> u32 {
        self.next += 1;
        let s = Stream { rate: rate.clamp(1000, 192_000), channels: channels.clamp(1, 2), bits: if bits == 8 { 8 } else { 16 }, gain: 1 << 16, ..Default::default() };
        self.streams.insert(self.next, s);
        self.next
    }

    /// Queue PCM bytes; `tag` comes back from `done` when they finished.
    pub fn write(&mut self, id: u32, pcm: &[u8], tag: u64, now: u64) -> bool {
        self.advance(now);
        let Some(s) = self.streams.get_mut(&id) else { return false };
        let size = (s.bits / 8 * s.channels) as usize;
        let frames = pcm.len() / size;
        let sample = |f: usize, c: usize| -> i16 {
            let c = c.min(s.channels as usize - 1);
            let o = f * size + c * (s.bits as usize / 8);
            if s.bits == 8 { ((pcm[o] as i16) - 128) << 8 } else { i16::from_le_bytes([pcm[o], pcm[o + 1]]) }
        };
        // nearest-neighbour resampling to 44.1 kHz
        let step = s.rate as u64; // source frames per RATE ticks
        let mut out = Vec::new();
        while (s.phase / RATE) < frames as u64 {
            let f = (s.phase / RATE) as usize;
            out.push([sample(f, 0), sample(f, 1)]);
            s.phase += step;
        }
        s.phase -= frames as u64 * RATE;
        s.written += out.len() as u64;
        s.queue.extend(out);
        s.buffers.push_back((tag, s.written));
        true
    }

    /// Mix everything due up to `now` (ns) into the ring.
    pub fn advance(&mut self, now: u64) {
        let target = frame_at(now);
        if self.mixed_until == 0 || target < self.mixed_until {
            self.mixed_until = target;
        }
        let n = (target - self.mixed_until).min(RATE) as usize;
        if n == 0 {
            return;
        }
        let mut mix = vec![[0i32; 2]; n];
        for s in self.streams.values_mut() {
            let k = n.min(s.queue.len());
            for (m, f) in mix.iter_mut().zip(s.queue.drain(..k)) {
                m[0] += (f[0] as i32 * s.gain) >> 16;
                m[1] += (f[1] as i32 * s.gain) >> 16;
            }
            s.consumed += k as u64;
        }
        self.ring.extend(mix.iter().map(|m| [m[0].clamp(-32768, 32767) as i16, m[1].clamp(-32768, 32767) as i16]));
        if self.ring.len() > RING_MAX {
            let extra = self.ring.len() - RING_MAX;
            self.ring.drain(..extra);
        }
        self.mixed_until = target;
    }

    /// A finished buffer's tag; Err(ns until the next one may finish), or
    /// Ok(u64::MAX) when the stream is closed and drained.
    pub fn done(&mut self, id: u32, now: u64) -> Result<u64, u64> {
        self.advance(now);
        let Some(s) = self.streams.get_mut(&id) else { return Ok(u64::MAX) };
        match s.buffers.front() {
            Some(&(tag, end)) if end <= s.consumed => {
                s.buffers.pop_front();
                Ok(tag)
            }
            Some(&(_, end)) => Err(((end - s.consumed) * 1_000_000_000).div_ceil(RATE)),
            None if s.closed => {
                self.streams.remove(&id);
                Ok(u64::MAX)
            }
            None => Err(10_000_000),
        }
    }

    /// 0 close, 1 volume (16.16 gain), 2 reset (drop queued audio; the
    /// buffers then finish at once), 3 frames played.
    pub fn control(&mut self, id: u32, op: u64, val: u64, now: u64) -> u64 {
        self.advance(now);
        let Some(s) = self.streams.get_mut(&id) else { return 0 };
        match op {
            0 => {
                s.closed = true;
                s.queue.clear();
                s.consumed = s.written;
            }
            1 => s.gain = val.min(1 << 20) as i32,
            2 => {
                s.queue.clear();
                s.consumed = s.written;
            }
            3 => return s.consumed,
            _ => return 0,
        }
        1
    }
}
