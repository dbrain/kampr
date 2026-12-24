//! The hash a copy travels under: SHA-256 of every byte before it, as the last 32 of the stream, so
//! the machine writing the files checks what the machine reading them sent, whatever carried it.

use crate::Fault;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};

const SEAL: usize = 32;

pub(crate) struct Sealer<W> {
    out: W,
    hash: Sha256,
}

impl<W: Write> Sealer<W> {
    pub fn new(out: W) -> Self {
        Self {
            out,
            hash: Sha256::new(),
        }
    }

    pub fn finish(mut self) -> io::Result<W> {
        let seal = self.hash.finalize();
        self.out.write_all(&seal)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.out.write(data)?;
        self.hash.update(&data[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Reads what a [`Sealer`] wrote. Its end is an error unless the seal agrees, so a reader that
/// reaches a clean end has the whole of it.
pub(crate) struct Unsealer<R> {
    from: R,
    hash: Sha256,
    held: Vec<u8>,
    at: usize,
    ended: bool,
}

impl<R: Read> Unsealer<R> {
    pub fn new(from: R) -> Self {
        Self {
            from,
            hash: Sha256::new(),
            held: Vec::new(),
            at: 0,
            ended: false,
        }
    }

    /// Holds back the last [`SEAL`] bytes seen, which are the seal if nothing follows them.
    fn fill(&mut self) -> io::Result<()> {
        let mut chunk = [0; 16 * 1024];
        while !self.ended && self.held.len() - self.at <= SEAL {
            self.held.drain(..self.at);
            self.at = 0;
            match self.from.read(&mut chunk)? {
                0 => self.ended = true,
                n => self.held.extend_from_slice(&chunk[..n]),
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for Unsealer<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.fill()?;
        let left = &self.held[self.at..];
        if left.len() <= SEAL {
            let whole = left == self.hash.clone().finalize().as_slice();
            return match whole {
                true => Ok(0),
                false => {
                    Err(Fault::new("the copy arrived damaged or cut short, so nothing was written").into())
                }
            };
        }
        let n = out.len().min(left.len() - SEAL);
        out[..n].copy_from_slice(&left[..n]);
        self.hash.update(&out[..n]);
        self.at += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(data: &[u8]) -> Vec<u8> {
        let mut sealer = Sealer::new(Vec::new());
        sealer.write_all(data).unwrap();
        sealer.finish().unwrap()
    }

    fn opened(data: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        Unsealer::new(data).read_to_end(&mut out).map(|_| out)
    }

    #[test]
    fn what_was_sealed_opens_and_anything_else_is_an_error() {
        for len in [0, 1, 31, 32, 33, 16 * 1024, 100_000] {
            let data: Vec<u8> = (0..len).map(|n| (n % 251) as u8).collect();
            let whole = sealed(&data);
            assert_eq!(opened(&whole).unwrap(), data, "{len}");
            for cut in [0, whole.len() - 32, whole.len() - 1] {
                assert!(opened(&whole[..cut]).is_err(), "{len} cut at {cut}");
            }
            let mut bent = whole.clone();
            bent[len / 2] ^= 1;
            assert!(opened(&bent).is_err(), "{len} bent");
        }
    }
}
