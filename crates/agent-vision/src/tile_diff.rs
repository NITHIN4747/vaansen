use xxhash_rust::xxh3::Xxh3;

use crate::error::VisionError;

pub const TILE_SIZE: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRegion {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FrameDiff {
    pub frame_hash: u64,
    pub dirty_tiles: Vec<DirtyRegion>,
    pub changed_ratio: f32,
}

#[derive(Debug, Default)]
pub struct TileDiffer {
    width: u32,
    height: u32,
    prev_hashes: Vec<u64>,
}

impl TileDiffer {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.width = 0;
        self.height = 0;
        self.prev_hashes.clear();
    }

    pub fn diff_rgba(
        &mut self,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> Result<FrameDiff, VisionError> {
        let expected_len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if width == 0 || height == 0 || rgba.len() != expected_len {
            return Err(VisionError::InvalidFrame {
                width,
                height,
                len: rgba.len(),
            });
        }

        let cols = width.div_ceil(TILE_SIZE);
        let rows = height.div_ceil(TILE_SIZE);
        let total_tiles = (cols as usize).saturating_mul(rows as usize);

        let dimensions_changed = self.width != width || self.height != height;
        if dimensions_changed {
            self.width = width;
            self.height = height;
            self.prev_hashes.resize(total_tiles, 0);
        }

        let stride = (width as usize).saturating_mul(4);
        let mut dirty_tiles = Vec::new();
        let mut frame_hasher = Xxh3::new();

        for row in 0..rows {
            let y = row * TILE_SIZE;
            let tile_h = TILE_SIZE.min(height - y);
            for col in 0..cols {
                let x = col * TILE_SIZE;
                let tile_w = TILE_SIZE.min(width - x);
                let tile_idx = (row as usize) * (cols as usize) + (col as usize);

                let mut tile_hasher = Xxh3::new();
                let row_bytes = (tile_w as usize) * 4;
                let x_byte = (x as usize) * 4;
                for dy in 0..tile_h {
                    let start = ((y + dy) as usize) * stride + x_byte;
                    let slice = &rgba[start..start + row_bytes];
                    tile_hasher.update(slice);
                }
                let hash = tile_hasher.digest();
                frame_hasher.update(&hash.to_le_bytes());

                if dimensions_changed || self.prev_hashes[tile_idx] != hash {
                    self.prev_hashes[tile_idx] = hash;
                    dirty_tiles.push(DirtyRegion {
                        x,
                        y,
                        width: tile_w,
                        height: tile_h,
                    });
                }
            }
        }

        let changed_ratio = if total_tiles == 0 {
            0.0
        } else {
            (dirty_tiles.len() as f32) / (total_tiles as f32)
        };

        Ok(FrameDiff {
            frame_hash: frame_hasher.digest(),
            dirty_tiles,
            changed_ratio,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_frame_produces_zero_dirty_tiles_and_single_pixel_isolates_one_tile() {
        let mut differ = TileDiffer::new();
        let width = 1280_u32;
        let height = 720_u32;
        let mut frame = vec![0x20_u8; (width as usize) * (height as usize) * 4];

        let first = differ.diff_rgba(&frame, width, height).expect("first diff");
        assert_eq!(first.changed_ratio, 1.0);
        assert!(!first.dirty_tiles.is_empty());

        let second = differ
            .diff_rgba(&frame, width, height)
            .expect("second diff");
        assert_eq!(second.changed_ratio, 0.0);
        assert!(second.dirty_tiles.is_empty());
        assert_eq!(first.frame_hash, second.frame_hash);

        // Mutate a single pixel at (130, 70) -> tile (128, 64)
        let idx = ((70 * width + 130) as usize) * 4;
        frame[idx] = 0xFF;
        let third = differ.diff_rgba(&frame, width, height).expect("third diff");
        assert_eq!(third.dirty_tiles.len(), 1);
        assert_eq!(
            third.dirty_tiles[0],
            DirtyRegion {
                x: 128,
                y: 64,
                width: 64,
                height: 64
            }
        );
        assert!(third.changed_ratio < 0.05);
    }
}
