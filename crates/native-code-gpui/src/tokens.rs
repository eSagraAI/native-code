//! Design tokens for the OpenBot/MausBot-grade UI evolution (fase P0).
//!
//! One typed scale per dimension — spacing, corner radii, control heights,
//! type sizes and motion — so surfaces stop improvising values. The chrome
//! stays strictly monochrome (see `theme.rs`); these tokens carry no color.
//! Durations and easings mirror the reference products: hover is instant,
//! presses shrink to 97%, and everything settles in 120–300ms on a standard
//! curve. Views that animate on the shared clock (`pulse.rs`) already hold
//! still under reduced motion; these tokens only name the rhythm.

use std::time::Duration;

// Each scale is the shared vocabulary for the P0 surfaces: every step is
// named up front so surfaces stop improvising values, and steps light up as
// views adopt them (the same pattern as `mobile/mod.rs`). Until a step is
// adopted it is intentionally unused.
#[allow(dead_code)]
/// Spacing scale in pixels, 2..32.
pub(crate) mod space {
    pub(crate) const XS: f32 = 2.;
    pub(crate) const SM: f32 = 4.;
    pub(crate) const MD: f32 = 8.;
    pub(crate) const LG: f32 = 12.;
    pub(crate) const XL: f32 = 16.;
    pub(crate) const XXL: f32 = 24.;
    pub(crate) const XXXL: f32 = 32.;
}

#[allow(dead_code)]
/// Corner radii in pixels: xs..modal, plus the full pill.
pub(crate) mod radius {
    pub(crate) const XS: f32 = 4.;
    pub(crate) const SM: f32 = 6.;
    pub(crate) const MD: f32 = 8.;
    pub(crate) const LG: f32 = 12.;
    pub(crate) const CARD: f32 = 14.;
    pub(crate) const XL: f32 = 20.;
    /// Message bubbles and the composer pill.
    pub(crate) const BUBBLE: f32 = 22.;
    pub(crate) const MODAL: f32 = 30.;
    pub(crate) const PILL: f32 = 999.;
}

#[allow(dead_code)]
/// Control heights in pixels, xs..xl.
pub(crate) mod control {
    pub(crate) const XS: f32 = 24.;
    pub(crate) const SM: f32 = 28.;
    pub(crate) const MD: f32 = 32.;
    pub(crate) const LG: f32 = 36.;
    pub(crate) const XL: f32 = 40.;
}

#[allow(dead_code)]
/// The type scale: each size paired with its line height.
pub(crate) mod type_scale {
    /// 12..24px sizes, smallest first.
    pub(crate) const SIZES: [f32; 7] = [12., 13., 14., 15., 16., 18., 24.];
    /// Line heights paired with [`SIZES`].
    pub(crate) const LINE_HEIGHTS: [f32; 7] = [16., 18., 20., 22., 24., 28., 32.];
}

#[allow(dead_code)]
/// Motion rhythm: durations, the press scale and the standard easings.
pub(crate) mod motion {
    use super::Duration;

    /// Micro feedback: fades and small state changes.
    pub(crate) const FAST: Duration = Duration::from_millis(120);
    /// The default transition.
    pub(crate) const NORMAL: Duration = Duration::from_millis(160);
    /// Panels and cards settling.
    pub(crate) const SLOW: Duration = Duration::from_millis(200);
    /// Overlays arriving.
    pub(crate) const OVERLAY: Duration = Duration::from_millis(240);
    /// Zooming surfaces; the slowest decorative move.
    pub(crate) const ZOOM: Duration = Duration::from_millis(300);
    /// Press feedback: a held control shrinks to 97%.
    pub(crate) const PRESS_SCALE: f32 = 0.97;

    /// `cubic-bezier(0.23, 1, 0.32, 1)`: quick to respond, gentle to settle.
    pub(crate) fn ease_out(t: f32) -> f32 {
        crate::reveal::bezier(t, 0.23, 1., 0.32, 1.)
    }
    /// `cubic-bezier(0.77, 0, 0.175, 1)`: a slow start and a slow end.
    pub(crate) fn ease_in_out(t: f32) -> f32 {
        crate::reveal::bezier(t, 0.77, 0., 0.175, 1.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scales_are_ordered_and_cover_their_ranges() {
        let spaces = [
            space::XS,
            space::SM,
            space::MD,
            space::LG,
            space::XL,
            space::XXL,
            space::XXXL,
        ];
        assert!(spaces.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!((spaces[0], spaces[6]), (2., 32.));

        let radii = [
            radius::XS,
            radius::SM,
            radius::MD,
            radius::LG,
            radius::CARD,
            radius::XL,
            radius::BUBBLE,
            radius::MODAL,
            radius::PILL,
        ];
        assert!(radii.windows(2).all(|pair| pair[0] < pair[1]));

        let controls = [
            control::XS,
            control::SM,
            control::MD,
            control::LG,
            control::XL,
        ];
        assert!(controls.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!((controls[0], controls[4]), (24., 40.));
    }

    #[test]
    fn every_type_size_has_a_taller_line_height() {
        assert_eq!(type_scale::SIZES.len(), type_scale::LINE_HEIGHTS.len());
        assert_eq!(type_scale::SIZES[0], 12.);
        assert_eq!(type_scale::SIZES[6], 24.);
        for (size, line) in type_scale::SIZES
            .iter()
            .zip(type_scale::LINE_HEIGHTS.iter())
        {
            assert!(line > size, "{size}px needs a taller line than {line}px");
        }
        assert!(type_scale::SIZES.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn motion_durations_run_fast_to_zoom() {
        use motion::*;
        let durations = [FAST, NORMAL, SLOW, OVERLAY, ZOOM];
        assert!(durations.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(FAST, Duration::from_millis(120));
        assert_eq!(ZOOM, Duration::from_millis(300));
        assert!([PRESS_SCALE].iter().all(|s| *s > 0.9 && *s < 1.));
    }

    #[test]
    fn easings_hit_their_endpoints_and_stay_monotonic() {
        use motion::*;
        for ease in [ease_out, ease_in_out] {
            assert_eq!(ease(0.), 0.);
            assert_eq!(ease(1.), 1.);
            let samples: Vec<f32> = (0..=20).map(|i| ease(i as f32 / 20.)).collect();
            assert!(
                samples.windows(2).all(|pair| pair[0] <= pair[1] + 1e-4),
                "an easing never runs backwards: {samples:?}"
            );
        }
        // Ease-out covers most of the distance early; ease-in-out accelerates
        // through the middle (cubic-bezier(0.77, 0, 0.175, 1) sits at ≈0.596
        // halfway across its domain).
        assert!(ease_out(0.3) > 0.5);
        assert!((ease_in_out(0.5) - 0.596).abs() < 0.02);
        assert!(ease_in_out(0.2) < 0.2);
    }
}
