//! Colour tables, exact palettes and deterministic median cut.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap};

pub(crate) struct ColourTable {
    pub(crate) entries: Vec<[u8; 3]>, // padded to table_len
    pub(crate) table_len: u16,        // power of two, 2..=256
    pub(crate) size_field: u8,        // log2(table_len) - 1
}

pub(crate) struct IndexedImage {
    pub(crate) table: ColourTable,
    pub(crate) transparent_index: u8,
    pub(crate) has_transparency: bool,
    /// Distinct colours the pixels had, besides transparency.
    pub(crate) colours: usize,
    pub(crate) indices: Vec<u8>,
}

/// A single median-cut box holding `(packed RGB, pixel count)` entries.
struct ColourBox {
    entries: Vec<(u32, u64)>,
}

impl ColourBox {
    fn total_count(&self) -> u64 {
        self.entries.iter().map(|&(_, count)| count).sum()
    }

    fn min_key(&self) -> u32 {
        self.entries
            .iter()
            .map(|&(key, _)| key)
            .min()
            .unwrap_or_default()
    }

    /// The largest of the R, G and B channel ranges.
    fn range(&self) -> u32 {
        let (min, max) = self.channel_bounds();
        (0..3)
            .map(|channel| u32::from(max[channel] - min[channel]))
            .max()
            .unwrap_or_default()
    }

    fn channel_bounds(&self) -> ([u8; 3], [u8; 3]) {
        let mut min = [u8::MAX; 3];
        let mut max = [0u8; 3];
        for &(key, _) in &self.entries {
            let channels = channels(key);
            for channel in 0..3 {
                min[channel] = min[channel].min(channels[channel]);
                max[channel] = max[channel].max(channels[channel]);
            }
        }
        (min, max)
    }

    /// The channel with the largest range, ties in R, G, B order.
    fn widest_channel(&self) -> usize {
        let (min, max) = self.channel_bounds();
        let mut best = 0;
        let mut best_range = 0;
        for channel in 0..3 {
            let range = u32::from(max[channel] - min[channel]);
            if range > best_range {
                best_range = range;
                best = channel;
            }
        }
        best
    }

    fn split(mut self) -> (ColourBox, ColourBox) {
        let channel = self.widest_channel();
        self.entries
            .sort_by_key(|&(key, _)| (channels(key)[channel], key));
        let half = self.total_count().div_ceil(2);
        let mut cumulative = 0u64;
        let mut split = 0usize;
        for (index, &(_, count)) in self.entries.iter().enumerate() {
            cumulative += count;
            if cumulative >= half {
                split = index + 1;
                break;
            }
        }
        split = split.clamp(1, self.entries.len() - 1);
        let right = self.entries.split_off(split);
        (
            ColourBox {
                entries: self.entries,
            },
            ColourBox { entries: right },
        )
    }

    fn average(&self) -> [u8; 3] {
        let total = self.total_count();
        let mut sums = [0u64; 3];
        for &(key, count) in &self.entries {
            let channels = channels(key);
            for channel in 0..3 {
                sums[channel] += u64::from(channels[channel]) * count;
            }
        }
        let mut average = [0u8; 3];
        for channel in 0..3 {
            average[channel] = ((sums[channel] + total / 2) / total) as u8;
        }
        average
    }
}

fn channels(key: u32) -> [u8; 3] {
    [(key >> 16) as u8, (key >> 8) as u8, key as u8]
}

fn pack([red, green, blue]: [u8; 3]) -> u32 {
    (u32::from(red) << 16) | (u32::from(green) << 8) | u32::from(blue)
}

fn median_cut(counts: &BTreeMap<u32, u64>, capacity: usize) -> Vec<[u8; 3]> {
    let mut boxes = vec![ColourBox {
        entries: counts.iter().map(|(&key, &count)| (key, count)).collect(),
    }];

    while boxes.len() < capacity {
        let mut chosen = None;
        let mut best_key = None;
        for (index, colour_box) in boxes.iter().enumerate() {
            if colour_box.entries.len() < 2 {
                continue;
            }
            let key = (
                colour_box.range(),
                colour_box.total_count(),
                Reverse(colour_box.min_key()),
            );
            if best_key.as_ref().is_none_or(|best| key > *best) {
                best_key = Some(key);
                chosen = Some(index);
            }
        }
        let Some(index) = chosen else {
            break;
        };
        let colour_box = boxes.remove(index);
        let (left, right) = colour_box.split();
        boxes.push(left);
        boxes.push(right);
    }

    let mut colours: Vec<[u8; 3]> = boxes.iter().map(ColourBox::average).collect();
    colours.sort_by_key(|colour| pack(*colour));
    colours.dedup();
    colours
}

fn nearest(colors: &[[u8; 3]], key: u32) -> u8 {
    let [red, green, blue] = channels(key);
    let mut best = 0u8;
    let mut best_distance = u32::MAX;
    for (index, colour) in colors.iter().enumerate() {
        let dr = u32::from(red).abs_diff(u32::from(colour[0]));
        let dg = u32::from(green).abs_diff(u32::from(colour[1]));
        let db = u32::from(blue).abs_diff(u32::from(colour[2]));
        let distance = dr * dr + dg * dg + db * db;
        if distance < best_distance {
            best_distance = distance;
            best = index as u8;
        }
    }
    best
}

/// Builds a deterministic palette and one index per RGBA pixel.
///
/// Alpha below 128 maps to one transparent slot at index 0; every other pixel
/// maps to its exact colour (at most 256 distinct) or the nearest median-cut
/// colour.
pub(crate) fn index_pixels(rgba: &[u8]) -> IndexedImage {
    let mut counts: BTreeMap<u32, u64> = BTreeMap::new();
    let mut has_transparency = false;
    for pixel in rgba.as_chunks::<4>().0 {
        if pixel[3] < 128 {
            has_transparency = true;
        } else {
            let key = pack([pixel[0], pixel[1], pixel[2]]);
            *counts.entry(key).or_insert(0) += 1;
        }
    }

    let capacity = if has_transparency { 255 } else { 256 };
    let exact = counts.len() <= capacity;
    let opaque_colors: Vec<[u8; 3]> = if exact {
        counts.keys().map(|&key| channels(key)).collect()
    } else {
        median_cut(&counts, capacity)
    };

    let mut entries: Vec<[u8; 3]> = Vec::with_capacity(opaque_colors.len() + 1);
    if has_transparency {
        entries.push([0, 0, 0]);
    }
    let opaque_start = entries.len();
    entries.extend_from_slice(&opaque_colors);

    let table_len = entries.len().max(1).next_power_of_two().max(2) as u16;
    let size_field = (table_len.trailing_zeros() - 1) as u8;
    entries.resize(usize::from(table_len), [0, 0, 0]);

    let transparent_index = 0u8;

    let mut exact_lookup: BTreeMap<u32, u8> = BTreeMap::new();
    if exact {
        for (offset, colour) in opaque_colors.iter().enumerate() {
            let index = (opaque_start + offset) as u8;
            exact_lookup.insert(pack(*colour), index);
        }
    }

    let mut memo: HashMap<u32, u8> = HashMap::new();
    let mut indices = Vec::with_capacity(rgba.len() / 4);
    for pixel in rgba.as_chunks::<4>().0 {
        if pixel[3] < 128 {
            indices.push(transparent_index);
            continue;
        }
        let key = pack([pixel[0], pixel[1], pixel[2]]);
        let index = if exact {
            exact_lookup.get(&key).copied().unwrap_or(transparent_index)
        } else {
            *memo
                .entry(key)
                .or_insert_with(|| (opaque_start + usize::from(nearest(&opaque_colors, key))) as u8)
        };
        indices.push(index);
    }

    IndexedImage {
        table: ColourTable {
            entries,
            table_len,
            size_field,
        },
        transparent_index,
        has_transparency,
        colours: counts.len(),
        indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_palette_is_sorted_and_padded() {
        // Three distinct colours: red, green, blue.
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255];
        let indexed = index_pixels(&rgba);
        assert_eq!(indexed.table.entries[0], [0, 0, 255]);
        assert_eq!(indexed.table.entries[1], [0, 255, 0]);
        assert_eq!(indexed.table.entries[2], [255, 0, 0]);
        assert_eq!(indexed.table.table_len, 4);
        assert_eq!(indexed.table.size_field, 1);
        assert_eq!(indexed.indices, vec![2, 1, 0]);
        assert!(!indexed.has_transparency);
    }

    #[test]
    fn transparent_pixels_take_index_zero() {
        let rgba = [10, 20, 30, 0, 40, 50, 60, 255];
        let indexed = index_pixels(&rgba);
        assert!(indexed.has_transparency);
        assert_eq!(indexed.transparent_index, 0);
        assert_eq!(indexed.table.entries[0], [0, 0, 0]);
        assert_eq!(indexed.table.entries[1], [40, 50, 60]);
        assert_eq!(indexed.indices, vec![0, 1]);
    }

    #[test]
    fn alpha_threshold_splits_at_128() {
        let rgba = [1, 2, 3, 127, 1, 2, 3, 128];
        let indexed = index_pixels(&rgba);
        assert!(indexed.has_transparency);
        assert_eq!(indexed.indices, vec![0, 1]);
    }

    #[test]
    fn all_transparent_image_uses_two_entry_table() {
        let rgba = [9, 9, 9, 0, 8, 8, 8, 1];
        let indexed = index_pixels(&rgba);
        assert_eq!(indexed.table.table_len, 2);
        assert_eq!(indexed.table.size_field, 0);
        assert_eq!(indexed.table.entries, vec![[0, 0, 0], [0, 0, 0]]);
        assert_eq!(indexed.indices, vec![0, 0]);
    }

    #[test]
    fn median_cut_reduces_to_256_and_is_deterministic() {
        let rgba = gradient_rgba(64, 64); // 4096 distinct colours
        let first = index_pixels(&rgba);
        let second = index_pixels(&rgba);
        assert_eq!(first.table.table_len, 256);
        assert_eq!(first.table.size_field, 7);
        assert_eq!(first.table.entries, second.table.entries);
        assert_eq!(first.indices, second.indices);
    }

    #[test]
    fn median_cut_with_transparency_leaves_255_opaque_slots() {
        // 4096 opaque colours plus one transparent pixel.
        let mut rgba = gradient_rgba(64, 64);
        rgba.extend_from_slice(&[0, 0, 0, 0]);
        let indexed = index_pixels(&rgba);
        assert_eq!(indexed.table.table_len, 256);
        assert_eq!(indexed.table.entries[0], [0, 0, 0]);
        assert!(indexed
            .indices
            .iter()
            .all(|&i| u16::from(i) < indexed.table.table_len));
    }

    #[test]
    fn every_index_is_below_table_len() {
        let rgba = gradient_rgba(32, 32);
        let indexed = index_pixels(&rgba);
        let limit = indexed.table.table_len;
        assert!(indexed
            .indices
            .iter()
            .all(|&index| u16::from(index) < limit));
    }

    fn gradient_rgba(width: u32, height: u32) -> Vec<u8> {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                data.extend_from_slice(&[
                    (x * 255 / (width - 1)) as u8,
                    (y * 255 / (height - 1)) as u8,
                    (((x + y) * 255) / (width + height - 2)) as u8,
                    255,
                ]);
            }
        }
        data
    }
}
