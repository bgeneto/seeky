//! Deterministic 3-channel 8-bit raster operations for detection +
//! recognition OCR (SPEC-0009-R9): bilinear resize, normalization to NCHW,
//! bicubic perspective crop, and rotation. Pure integer/float code with a
//! fixed evaluation order, so the same pixels always give the same bytes.

use seeky_core::{ImageLayout, ImagePreprocessingSpec, InferError};

use crate::Result;

/// Interleaved 3-channel raster in the channel order its owner chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Raster {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Raster {
    /// Wrap interleaved RGB/BGR bytes; `None` when the length disagrees.
    pub(crate) fn new(width: usize, height: usize, data: Vec<u8>) -> Option<Self> {
        (width > 0 && height > 0 && data.len() == width * height * 3).then_some(Self {
            width,
            height,
            data,
        })
    }

    /// Swap the first and third channel (RGB <-> BGR) in place.
    pub(crate) fn swap_red_blue(&mut self) {
        for pixel in self.data.as_chunks_mut::<3>().0 {
            pixel.swap(0, 2);
        }
    }

    fn at(&self, x: usize, y: usize, channel: usize) -> u8 {
        self.data[(y * self.width + x) * 3 + channel]
    }

    /// Bilinear resize with half-pixel centres and edge clamping, no
    /// anti-aliasing (the convention the reference runtime uses).
    pub(crate) fn resize_bilinear(&self, width: usize, height: usize) -> Self {
        let xs = axis_taps(self.width, width);
        let ys = axis_taps(self.height, height);
        let mut data = vec![0u8; width * height * 3];
        for (dy, &(y0, y1, fy)) in ys.iter().enumerate() {
            for (dx, &(x0, x1, fx)) in xs.iter().enumerate() {
                for channel in 0..3 {
                    let top = f64::from(self.at(x0, y0, channel)) * (1.0 - fx)
                        + f64::from(self.at(x1, y0, channel)) * fx;
                    let bottom = f64::from(self.at(x0, y1, channel)) * (1.0 - fx)
                        + f64::from(self.at(x1, y1, channel)) * fx;
                    let value = top * (1.0 - fy) + bottom * fy;
                    data[(dy * width + dx) * 3 + channel] = saturate(value);
                }
            }
        }
        Self {
            width,
            height,
            data,
        }
    }

    /// Normalize into a `[1, 3, H, W]` (or NHWC) tensor padded with zeros to
    /// `padded_width` columns: `(value * rescale - mean[c]) / std[c]`.
    pub(crate) fn to_tensor(
        &self,
        spec: &ImagePreprocessingSpec,
        padded_width: usize,
    ) -> Result<(Vec<usize>, Vec<f32>)> {
        let width = padded_width.max(self.width);
        let plane = width * self.height;
        let mut values = vec![0f32; plane * 3];
        let rescale = f64::from(spec.rescale_factor);
        let mean = spec.mean.map(f64::from);
        let std = spec.std.map(f64::from);
        for y in 0..self.height {
            for x in 0..self.width {
                for channel in 0..3 {
                    let value = (f64::from(self.at(x, y, channel)) * rescale - mean[channel])
                        / std[channel];
                    let index = match spec.layout {
                        ImageLayout::Nchw => channel * plane + y * width + x,
                        ImageLayout::Nhwc => (y * width + x) * 3 + channel,
                    };
                    values[index] = value as f32;
                }
            }
        }
        let shape = match spec.layout {
            ImageLayout::Nchw => vec![1, 3, self.height, width],
            ImageLayout::Nhwc => vec![1, self.height, width, 3],
        };
        if values.iter().any(|value| !value.is_finite()) {
            return Err(InferError::NonFiniteOutput);
        }
        Ok((shape, values))
    }

    /// Rotate 90 degrees counter-clockwise.
    pub(crate) fn rotate_ccw(&self) -> Self {
        let width = self.height;
        let height = self.width;
        let mut data = vec![0u8; width * height * 3];
        for y in 0..height {
            for x in 0..width {
                for channel in 0..3 {
                    data[(y * width + x) * 3 + channel] = self.at(self.width - 1 - y, x, channel);
                }
            }
        }
        Self {
            width,
            height,
            data,
        }
    }

    /// Warp the quadrilateral `corners` (top-left, top-right, bottom-right,
    /// bottom-left) onto a `width` x `height` rectangle with bicubic sampling
    /// and replicated borders. `None` when the quadrilateral is degenerate.
    pub(crate) fn perspective_crop(
        &self,
        corners: &[[f64; 2]; 4],
        width: usize,
        height: usize,
    ) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let target = [
            [0.0, 0.0],
            [width as f64, 0.0],
            [width as f64, height as f64],
            [0.0, height as f64],
        ];
        // Maps an output pixel to its source position (inverse warp).
        let map = homography(&target, corners)?;
        let mut data = vec![0u8; width * height * 3];
        for y in 0..height {
            for x in 0..width {
                let (fx, fy) = (x as f64, y as f64);
                let w = map[6] * fx + map[7] * fy + map[8];
                if w == 0.0 || !w.is_finite() {
                    return None;
                }
                let sx = quantize((map[0] * fx + map[1] * fy + map[2]) / w);
                let sy = quantize((map[3] * fx + map[4] * fy + map[5]) / w);
                for channel in 0..3 {
                    data[(y * width + x) * 3 + channel] = self.bicubic(sx, sy, channel);
                }
            }
        }
        Some(Self {
            width,
            height,
            data,
        })
    }

    fn bicubic(&self, x: f64, y: f64, channel: usize) -> u8 {
        let x0 = x.floor();
        let y0 = y.floor();
        let wx = cubic_weights(x - x0);
        let wy = cubic_weights(y - y0);
        let mut sum = 0.0;
        for (j, weight_y) in wy.iter().enumerate() {
            let sy = clamp_index(y0 as i64 - 1 + j as i64, self.height);
            let mut row = 0.0;
            for (i, weight_x) in wx.iter().enumerate() {
                let sx = clamp_index(x0 as i64 - 1 + i as i64, self.width);
                row += f64::from(self.at(sx, sy, channel)) * weight_x;
            }
            sum += row * weight_y;
        }
        saturate(sum)
    }
}

/// Source taps `(left, right, weight_right)` for each output column.
fn axis_taps(source: usize, target: usize) -> Vec<(usize, usize, f64)> {
    let scale = source as f64 / target as f64;
    let last = source - 1;
    (0..target)
        .map(|index| {
            let position = (index as f64 + 0.5) * scale - 0.5;
            let floor = position.floor();
            let mut weight = position - floor;
            let mut left = floor as i64;
            if left < 0 {
                left = 0;
                weight = 0.0;
            }
            let mut left = left as usize;
            if left >= last {
                left = last;
                weight = 0.0;
            }
            (left, (left + 1).min(last), weight)
        })
        .collect()
}

/// Sub-pixel positions are quantized to 1/32 pixel, as the reference warp does.
fn quantize(value: f64) -> f64 {
    (value * 32.0).round() / 32.0
}

fn clamp_index(value: i64, length: usize) -> usize {
    value.clamp(0, length as i64 - 1) as usize
}

/// Keys cubic convolution weights with `a = -0.75`.
fn cubic_weights(t: f64) -> [f64; 4] {
    const A: f64 = -0.75;
    let w0 = ((A * (t + 1.0) - 5.0 * A) * (t + 1.0) + 8.0 * A) * (t + 1.0) - 4.0 * A;
    let w1 = ((A + 2.0) * t - (A + 3.0)) * t * t + 1.0;
    let w2 = ((A + 2.0) * (1.0 - t) - (A + 3.0)) * (1.0 - t) * (1.0 - t) + 1.0;
    [w0, w1, w2, 1.0 - w0 - w1 - w2]
}

fn saturate(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

/// 3x3 projective map (row-major, `h[8]` = 1) taking `from[i]` to `to[i]`.
fn homography(from: &[[f64; 2]; 4], to: &[[f64; 2]; 4]) -> Option<[f64; 9]> {
    let mut system = [[0f64; 9]; 8];
    for index in 0..4 {
        let [x, y] = from[index];
        let [u, v] = to[index];
        system[index] = [x, y, 1.0, 0.0, 0.0, 0.0, -x * u, -y * u, u];
        system[index + 4] = [0.0, 0.0, 0.0, x, y, 1.0, -x * v, -y * v, v];
    }
    let solution = solve(system)?;
    Some([
        solution[0],
        solution[1],
        solution[2],
        solution[3],
        solution[4],
        solution[5],
        solution[6],
        solution[7],
        1.0,
    ])
}

/// Gaussian elimination with partial pivoting on an 8x8 augmented system.
fn solve(mut system: [[f64; 9]; 8]) -> Option<[f64; 8]> {
    for column in 0..8 {
        let pivot = (column..8).max_by(|&left, &right| {
            system[left][column]
                .abs()
                .total_cmp(&system[right][column].abs())
                .then(right.cmp(&left))
        })?;
        if system[pivot][column].abs() < 1e-12 {
            return None;
        }
        system.swap(column, pivot);
        for row in 0..8 {
            if row == column {
                continue;
            }
            let factor = system[row][column] / system[column][column];
            if factor == 0.0 {
                continue;
            }
            let pivot_row = system[column];
            for (target, source) in system[row][column..].iter_mut().zip(&pivot_row[column..]) {
                *target -= factor * source;
            }
        }
    }
    let mut solution = [0f64; 8];
    for (index, value) in solution.iter_mut().enumerate() {
        *value = system[index][8] / system[index][index];
        if !value.is_finite() {
            return None;
        }
    }
    Some(solution)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(width: usize, height: usize) -> Raster {
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                data.extend_from_slice(&[(x * 10) as u8, (y * 10) as u8, 7]);
            }
        }
        Raster::new(width, height, data).expect("raster")
    }

    #[test]
    fn identity_resize_and_crop_keep_pixels() {
        let image = gradient(6, 4);
        assert_eq!(image.resize_bilinear(6, 4), image);
        let crop = image
            .perspective_crop(&[[0.0, 0.0], [6.0, 0.0], [6.0, 4.0], [0.0, 4.0]], 6, 4)
            .expect("crop");
        assert_eq!(crop, image);
    }

    #[test]
    fn rotation_is_counter_clockwise() {
        let image = gradient(3, 2);
        let rotated = image.rotate_ccw();
        assert_eq!((rotated.width, rotated.height), (2, 3));
        // The top-right source pixel becomes the top-left output pixel.
        assert_eq!(rotated.at(0, 0, 0), image.at(2, 0, 0));
        assert_eq!(rotated.at(1, 2, 1), image.at(0, 1, 1));
    }

    #[test]
    fn degenerate_quadrilateral_is_refused() {
        let image = gradient(4, 4);
        assert!(
            image
                .perspective_crop(&[[1.0, 1.0], [1.0, 1.0], [1.0, 1.0], [1.0, 1.0]], 3, 3)
                .is_none()
        );
    }

    #[test]
    fn half_size_resize_averages_neighbours() {
        let data = vec![0, 0, 0, 100, 100, 100, 0, 0, 0, 100, 100, 100];
        let image = Raster::new(4, 1, data).expect("raster");
        let half = image.resize_bilinear(2, 1);
        assert_eq!(half.data, vec![50, 50, 50, 50, 50, 50]);
    }
}
