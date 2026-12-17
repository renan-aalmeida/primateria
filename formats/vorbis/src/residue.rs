//! Residues 0, 1 and 2 (spec section 8): VQ-coded spectral detail, read in
//! partitions whose classification picks a codebook per pass.

use primateria_core::{Error, Result};

use crate::bits::BitReader;
use crate::codebook::{get, Codebook};

pub(crate) struct Residue {
    kind: u32,
    begin: usize,
    end: usize,
    partition_size: usize,
    classifications: u32,
    classbook: usize,
    /// Per classification, the book of each of the 8 passes.
    books: Vec<[Option<usize>; 8]>,
}

impl Residue {
    /// `kind` is 0, 1 or 2. `Corrupt("vorbis: bad residue setup")` for a book
    /// past `books` or a pass book without a VQ lookup table.
    pub(crate) fn parse(r: &mut BitReader<'_>, kind: u32, books: &[Codebook]) -> Result<Self> {
        const BAD: Error = Error::Corrupt("vorbis: bad residue setup");
        let begin = get(r, 24)? as usize;
        let end = get(r, 24)? as usize;
        let partition_size = get(r, 24)? as usize + 1;
        let classifications = get(r, 6)? + 1;
        let classbook = get(r, 8)? as usize;
        if classbook >= books.len() {
            return Err(BAD);
        }
        let mut cascades = Vec::with_capacity(classifications as usize);
        for _ in 0..classifications {
            let low = get(r, 3)?;
            let high = if get(r, 1)? == 1 { get(r, 5)? } else { 0 };
            cascades.push(high << 3 | low);
        }
        let mut pass_books = Vec::with_capacity(cascades.len());
        for cascade in cascades {
            let mut passes = [None; 8];
            for (pass, slot) in passes.iter_mut().enumerate() {
                if cascade & (1 << pass) != 0 {
                    let book = get(r, 8)? as usize;
                    if !books.get(book).is_some_and(Codebook::has_lookup) {
                        return Err(BAD);
                    }
                    *slot = Some(book);
                }
            }
            pass_books.push(passes);
        }
        Ok(Residue {
            kind,
            begin,
            end,
            partition_size,
            classifications,
            classbook,
            books: pass_books,
        })
    }

    /// Adds this packet's residue into `vectors`, one per channel of the
    /// submap, all the same length; `skip[j]` marks a channel whose floor is
    /// unused. The end of the packet stops decoding and keeps what was read.
    pub(crate) fn decode(
        &self,
        r: &mut BitReader<'_>,
        books: &[Codebook],
        vectors: &mut [&mut [f32]],
        skip: &[bool],
    ) {
        if self.kind != 2 {
            self.decode_partitions(r, books, vectors, skip);
            return;
        }
        // Format 2 codes the channels interleaved as one vector, and is
        // skipped only when every channel is.
        if skip.iter().all(|&s| s) {
            return;
        }
        let channels = vectors.len();
        let n = vectors.first().map_or(0, |v| v.len());
        let mut interleaved = vec![0.0; n * channels];
        self.decode_partitions(r, books, &mut [&mut interleaved], &[false]);
        for (i, frame) in interleaved.chunks_exact(channels).enumerate() {
            for (vector, &value) in vectors.iter_mut().zip(frame) {
                vector[i] += value;
            }
        }
    }

    /// Spec 8.6.2, with the partition layout of format 0 or 1.
    fn decode_partitions(
        &self,
        r: &mut BitReader<'_>,
        books: &[Codebook],
        vectors: &mut [&mut [f32]],
        skip: &[bool],
    ) {
        let size = vectors.first().map_or(0, |v| v.len());
        let begin = self.begin.min(size);
        let end = self.end.min(size);
        let partitions = end.saturating_sub(begin) / self.partition_size;
        if partitions == 0 {
            return;
        }
        let classbook = &books[self.classbook];
        let per_word = classbook.dimensions;
        let mut classes = vec![0u32; vectors.len() * partitions];
        let widest = self
            .books
            .iter()
            .flatten()
            .flatten()
            .map(|&b| books[b].dimensions)
            .max();
        let mut values = vec![0.0; widest.unwrap_or(0)];
        for pass in 0..8 {
            let mut partition = 0;
            while partition < partitions {
                if pass == 0 {
                    for (j, &skipped) in skip.iter().enumerate() {
                        if skipped {
                            continue;
                        }
                        let Some(mut word) = classbook.decode(r) else {
                            return;
                        };
                        for i in (0..per_word).rev() {
                            if let Some(slot) = classes.get_mut(j * partitions + partition + i) {
                                if partition + i < partitions {
                                    *slot = word % self.classifications;
                                }
                            }
                            word /= self.classifications;
                        }
                    }
                }
                for _ in 0..per_word {
                    if partition >= partitions {
                        break;
                    }
                    for (j, vector) in vectors.iter_mut().enumerate() {
                        if skip[j] {
                            continue;
                        }
                        let class = classes[j * partitions + partition] as usize;
                        if let Some(book) = self.books[class][pass] {
                            let offset = begin + partition * self.partition_size;
                            if !self.decode_partition(r, &books[book], vector, offset, &mut values)
                            {
                                return;
                            }
                        }
                    }
                    partition += 1;
                }
            }
        }
    }

    /// One partition at `offset` (spec 8.6.3 and 8.6.4); `false` at the end of
    /// the packet. `values` is scratch for one VQ vector. Values that would
    /// land past the vector are dropped.
    fn decode_partition(
        &self,
        r: &mut BitReader<'_>,
        book: &Codebook,
        v: &mut [f32],
        offset: usize,
        values: &mut [f32],
    ) -> bool {
        let n = self.partition_size;
        let values = &mut values[..book.dimensions];
        // Format 0 interleaves each vector with stride n / dims; format 1
        // lays it out contiguously.
        let (count, stride, advance) = match self.kind {
            0 => (n / values.len(), n / values.len(), 1),
            _ => (n.div_ceil(values.len()), 1, values.len()),
        };
        for i in 0..count {
            let Some(entry) = book.decode(r) else {
                return false;
            };
            book.vector(entry, values);
            let start = offset + i * advance;
            for (j, &value) in values.iter().enumerate() {
                if let Some(x) = v.get_mut(start + j * stride) {
                    *x += value;
                }
            }
        }
        true
    }
}
