//! Lock-free single-producer / single-consumer sample ring.
//!
//! Capture threads write converted 48 kHz stereo `f32` frames. The mixer thread
//! reads them. Neither side takes a lock or allocates after construction.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Bounded SPSC ring of interleaved stereo samples.
pub struct SpscSampleRing {
    samples: Box<[AtomicU32]>,
    mask: usize,
    write: AtomicU64,
    read: AtomicU64,
}

impl SpscSampleRing {
    /// `capacity_samples` is rounded up to a power of two and at least 2.
    pub fn new(capacity_samples: usize) -> Self {
        let capacity = capacity_samples.max(2).next_power_of_two();
        let mut samples = Vec::with_capacity(capacity);
        samples.resize_with(capacity, || AtomicU32::new(0));
        Self {
            samples: samples.into_boxed_slice(),
            mask: capacity - 1,
            write: AtomicU64::new(0),
            read: AtomicU64::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.samples.len()
    }

    pub fn available(&self) -> usize {
        let write = self.write.load(Ordering::Acquire);
        let read = self.read.load(Ordering::Acquire);
        write.saturating_sub(read) as usize
    }

    pub fn free(&self) -> usize {
        self.capacity().saturating_sub(self.available())
    }

    /// Push as many samples as fit. Returns the number written.
    pub fn push(&self, src: &[f32]) -> usize {
        let mut write = self.write.load(Ordering::Relaxed);
        let read = self.read.load(Ordering::Acquire);
        let free = self
            .capacity()
            .saturating_sub(write.saturating_sub(read) as usize);
        let count = src.len().min(free);
        for sample in src.iter().take(count) {
            let index = (write as usize) & self.mask;
            self.samples[index].store(sample.to_bits(), Ordering::Relaxed);
            write = write.wrapping_add(1);
        }
        self.write.store(write, Ordering::Release);
        count
    }

    /// Pop up to `dst.len()` samples. Returns the number read.
    pub fn pop(&self, dst: &mut [f32]) -> usize {
        let mut read = self.read.load(Ordering::Relaxed);
        let write = self.write.load(Ordering::Acquire);
        let available = write.saturating_sub(read) as usize;
        let count = dst.len().min(available);
        for slot in dst.iter_mut().take(count) {
            let index = (read as usize) & self.mask;
            *slot = f32::from_bits(self.samples[index].load(Ordering::Relaxed));
            read = read.wrapping_add(1);
        }
        self.read.store(read, Ordering::Release);
        count
    }

    /// Fill `dst` from the ring and pad the remainder with silence.
    pub fn pop_or_silence(&self, dst: &mut [f32]) -> usize {
        let read = self.pop(dst);
        if read < dst.len() {
            dst[read..].fill(0.0);
        }
        read
    }

    pub fn clear(&self) {
        let write = self.write.load(Ordering::Acquire);
        self.read.store(write, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_round_trip() {
        let ring = SpscSampleRing::new(8);
        assert_eq!(ring.push(&[0.1, 0.2, 0.3, 0.4]), 4);
        let mut dst = [0.0f32; 4];
        assert_eq!(ring.pop(&mut dst), 4);
        assert_eq!(dst, [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(ring.available(), 0);
    }

    #[test]
    fn underrun_pads_silence() {
        let ring = SpscSampleRing::new(8);
        ring.push(&[0.5, -0.5]);
        let mut dst = [1.0f32; 4];
        assert_eq!(ring.pop_or_silence(&mut dst), 2);
        assert_eq!(dst, [0.5, -0.5, 0.0, 0.0]);
    }

    #[test]
    fn full_ring_drops_newest() {
        let ring = SpscSampleRing::new(4);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0, 4.0, 5.0]), 4);
        let mut dst = [0.0f32; 4];
        assert_eq!(ring.pop(&mut dst), 4);
        assert_eq!(dst, [1.0, 2.0, 3.0, 4.0]);
    }
}
