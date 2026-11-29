//! Logical scrollbar model from T3 VirtualTablePreview’s ScaledRows.
//! Real visible rows use their own layout heights, not these virtual units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceTrack {
    pub height: f64,
    pub viewport: f64,
    pub max_first: usize,
    step: f64,
    count: usize,
}

const ROW: f64 = 29.0;
const TRACK_CAP: f64 = 8_000_000.0;

impl SourceTrack {
    pub fn new(count: usize, viewport: f64) -> Self {
        let viewport = if viewport.is_finite() {
            viewport.max(0.0)
        } else {
            0.0
        };
        let height = (count as f64 * ROW).min(TRACK_CAP);
        let max_first = count.saturating_sub((viewport / ROW).floor() as usize);
        let scale = (height - viewport).max(1.0) / (max_first as f64 * ROW).max(1.0);
        Self {
            height,
            viewport,
            max_first,
            step: scale * ROW,
            count,
        }
    }

    /// First visible logical row, and the partial displacement into it.
    pub fn first(&self, offset: f64) -> (usize, f64) {
        if self.count == 0 || self.max_first == 0 || !offset.is_finite() {
            return (0, 0.0);
        }
        let index = offset.max(0.0) / self.step;
        let nearest = index.round();
        let index = if (index - nearest).abs() <= index.max(1.0) * f64::EPSILON * 4.0 {
            nearest
        } else {
            index
        };
        let first = (index.floor() as usize)
            .min(self.max_first)
            .min(self.count - 1);
        let fraction = if first >= self.max_first {
            0.0
        } else {
            index.fract()
        };
        (first, fraction)
    }

    /// T3 scales an input in physical pixels by the current row height.
    /// The measured tail uses native physical units.
    pub fn scroll_delta(&self, pixels: f32, physical_row_height: f32, tail: bool) -> f32 {
        if tail {
            pixels
        } else {
            (f64::from(pixels) * self.step / f64::from(physical_row_height.max(29.0))) as f32
        }
    }

    /// Deterministic line reveal in logical units. The physical viewport
    /// constrains the tail after it measures the visible wrapped rows.
    pub fn reveal(&self, line: usize) -> f64 {
        let row = line.max(1).min(self.count).saturating_sub(1);
        (row as f64 * self.step).min((self.height - self.viewport).max(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_avoids_pixel_precision_loss_at_the_max_reference_row_count() {
        let track = SourceTrack::new(5_000_000, 680.0);
        assert_eq!(track.height, 8_000_000.0);
        assert_eq!(track.max_first, 4_999_977);
        assert_eq!(track.first(track.reveal(8193)).0, 8192);
        assert_eq!(track.first(track.reveal(5_000_000)).0, track.max_first);
    }

    #[test]
    fn keyboard_delta_uses_the_measured_wrap_height_except_at_the_native_tail() {
        let track = SourceTrack::new(9_000, 580.0);
        assert_eq!(track.scroll_delta(29.0, 58.0, false), 14.5);
        assert_eq!(track.scroll_delta(-29.0, 58.0, false), -14.5);
        assert_eq!(track.scroll_delta(29.0, 58.0, true), 29.0);
    }

    #[test]
    fn short_files_have_no_virtual_scroll_and_normal_rows_keep_a_fraction() {
        let small = SourceTrack::new(5, 350.0);
        assert_eq!(small.reveal(5), 0.0);
        assert_eq!(small.first(0.0), (0, 0.0));
        let normal = SourceTrack::new(9000, 580.0);
        assert_eq!(normal.first(29.0 * 13.5), (13, 0.5));
    }
}
