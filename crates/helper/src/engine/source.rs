//! Content sources: zeros and `ChaCha20` keystreams. The keystream is seekable, so a random pass can be
//! verified (and sampled) by regenerating it at any offset (PRD §6.1).

use rand_chacha::ChaCha20Rng;
use rand_core::{Rng, SeedableRng};

pub type Seed = [u8; 32];

/// A sub-seed for one purpose (pass A, pass B, sample offsets) derived from the job's master seed.
pub fn derive(master: &Seed, tag: u64) -> Seed {
    let mut rng = ChaCha20Rng::from_seed(*master);
    rng.set_stream(tag);
    let mut out = [0u8; 32];
    rng.fill_bytes(&mut out);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceSpec {
    Zero,
    Stream(Seed),
}

pub struct Source {
    rng: Option<ChaCha20Rng>,
    pos: u64,
}

impl Source {
    pub fn new(spec: SourceSpec) -> Self {
        Self {
            rng: match spec {
                SourceSpec::Zero => None,
                SourceSpec::Stream(seed) => Some(ChaCha20Rng::from_seed(seed)),
            },
            pos: 0,
        }
    }

    /// Fills `buf` with the content that belongs at byte offset `off`. `off` and `buf.len()` are multiples of 4.
    pub fn fill(&mut self, off: u64, buf: &mut [u8]) {
        match &mut self.rng {
            None => buf.fill(0),
            Some(rng) => {
                debug_assert!(off.is_multiple_of(4) && buf.len().is_multiple_of(4));
                if off != self.pos {
                    rng.set_word_pos(u128::from(off / 4));
                }
                rng.fill_bytes(buf);
                self.pos = off + buf.len() as u64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stream_is_the_same_however_it_is_chunked_or_seeked() {
        let seed = [9u8; 32];
        let mut whole = vec![0u8; 4096];
        Source::new(SourceSpec::Stream(seed)).fill(0, &mut whole);
        let mut s = Source::new(SourceSpec::Stream(seed));
        let mut a = vec![0u8; 1024];
        let mut b = vec![0u8; 1024];
        s.fill(2048, &mut a);
        s.fill(512, &mut b);
        assert_eq!(a, whole[2048..3072]);
        assert_eq!(b, whole[512..1536]);
        assert!(whole.iter().any(|&x| x != 0));
    }

    #[test]
    fn derived_seeds_differ() {
        let m = [1u8; 32];
        assert_ne!(derive(&m, 1), derive(&m, 2));
        assert_ne!(derive(&m, 1), m);
    }
}
