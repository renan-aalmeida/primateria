//! Hash-chain LZ77 match finder (1M-position ring).

/// Longest copy the green alphabet can express (`prefix_code_for(4096)`).
pub(crate) const MAX_MATCH_LENGTH: usize = 4096;
/// Longest direct distance the 40-symbol distance alphabet can express.
pub(crate) const MAX_DISTANCE: usize = 1_048_456;

const HASH_SIZE: usize = 1 << 16;
const RING_SIZE: usize = 1 << 20;
const RING_MASK: usize = RING_SIZE - 1;
const NONE: u32 = u32::MAX;

/// Greedy LZ77 candidate finder: a 3-byte hash chain over a 1M-position ring.
pub(crate) struct Matcher {
    head: Vec<u32>,
    prev: Vec<u32>,
}

impl Matcher {
    /// A finder for an image of `len` pixels.
    pub(crate) fn new(len: usize) -> Self {
        Matcher {
            head: vec![NONE; HASH_SIZE],
            prev: vec![NONE; len.min(RING_SIZE)],
        }
    }

    /// Hashes the pixel's low three bytes into `0..HASH_SIZE`.
    fn hash(pixel: u32) -> usize {
        ((pixel & 0x00FF_FFFF).wrapping_mul(0x1E35_A7BD) >> 16) as usize & (HASH_SIZE - 1)
    }

    /// Records `pos` as the newest position for its hash.
    pub(crate) fn insert(&mut self, pos: usize, pixel: u32) {
        let hash = Self::hash(pixel);
        let ring = pos & RING_MASK;
        if let (Some(prev), Some(head)) = (self.prev.get_mut(ring), self.head.get_mut(hash)) {
            *prev = *head;
            *head = pos as u32;
        }
    }

    /// Best greedy match at `pos` as `(length, distance)`, or `None`.
    ///
    /// Only copies worth their tokens are reported: length ≥ 4, or length 3 at a
    /// distance of at most 64. At most `max_depth` candidates are compared, newest
    /// first, and distances are capped at `MAX_DISTANCE`.
    pub(crate) fn find(
        &self,
        pixels: &[u32],
        pos: usize,
        max_depth: usize,
    ) -> Option<(usize, usize)> {
        let pixel = *pixels.get(pos)?;
        let remaining = pixels.len() - pos;
        let max_len = remaining.min(MAX_MATCH_LENGTH);

        let mut candidate = *self.head.get(Self::hash(pixel))?;
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        let mut depth = 0usize;

        while candidate != NONE && depth < max_depth {
            let cand = candidate as usize;
            if cand >= pos {
                break;
            }
            let distance = pos - cand;
            if distance > MAX_DISTANCE {
                break;
            }

            let mut len = 0usize;
            while len < max_len && pixels[cand + len] == pixels[pos + len] {
                len += 1;
            }
            if len > best_len {
                best_len = len;
                best_dist = distance;
                if len == max_len {
                    break;
                }
            } else if len == best_len && len > 0 && distance < best_dist {
                best_dist = distance;
            }

            candidate = *self.prev.get(cand & RING_MASK)?;
            depth += 1;
        }

        if best_len >= 4 || (best_len == 3 && best_dist <= 64) {
            Some((best_len, best_dist))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_repeated_run() {
        let pixels = [10u32, 20, 30, 40, 10, 20, 30, 40, 10, 20, 30, 40];
        let mut matcher = Matcher::new(pixels.len());
        for (pos, &pixel) in pixels.iter().enumerate().take(4) {
            matcher.insert(pos, pixel);
        }
        assert_eq!(matcher.find(&pixels, 4, 8), Some((8, 4)));
    }

    #[test]
    fn match_length_is_capped_at_4096() {
        let pixels = vec![7u32; 5000];
        let mut matcher = Matcher::new(pixels.len());
        for (pos, &pixel) in pixels.iter().enumerate().take(10) {
            matcher.insert(pos, pixel);
        }
        assert_eq!(matcher.find(&pixels, 10, 8), Some((4096, 1)));
    }

    #[test]
    fn unique_pixels_have_no_match() {
        let pixels = [1u32, 2, 3, 4, 5, 6, 7, 8];
        let mut matcher = Matcher::new(pixels.len());
        for (pos, &pixel) in pixels.iter().enumerate().take(7) {
            matcher.insert(pos, pixel);
        }
        assert_eq!(matcher.find(&pixels, 7, 8), None);
    }

    #[test]
    fn prefers_the_smaller_distance_on_equal_length() {
        // Two length-3 matches at distances 4 and 8: keep the nearer one.
        let pixels = [1u32, 2, 3, 9, 1, 2, 3, 8, 1, 2, 3, 7];
        let mut matcher = Matcher::new(pixels.len());
        for (pos, &pixel) in pixels.iter().enumerate().take(8) {
            matcher.insert(pos, pixel);
        }
        assert_eq!(matcher.find(&pixels, 8, 8), Some((3, 4)));
    }

    #[test]
    fn short_matches_need_a_close_distance() {
        // The same three pixels recur at distance 100: length 3 is only worth a copy
        // when the distance is at most 64.
        let mut pixels = vec![1u32; 103];
        pixels[0..3].copy_from_slice(&[9, 8, 7]);
        pixels[100..103].copy_from_slice(&[9, 8, 7]);
        let mut matcher = Matcher::new(pixels.len());
        for (pos, &pixel) in pixels.iter().enumerate().take(100) {
            matcher.insert(pos, pixel);
        }
        assert_eq!(matcher.find(&pixels, 100, 8), None);
    }
}
