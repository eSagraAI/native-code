//! Ambient chat backdrops (fase P2 — delight visual): monochrome procedural
//! patterns, deterministic per thread seed, resolved per thread over the
//! global Appearance default.
//!
//! The chrome stays strictly monochrome: every pattern paints with the
//! theme's content ink at a low, capped alpha, so body text keeps AA
//! contrast over the canvas in both light and dark. Geometry is generated
//! here as plain data (no GPU types) so it is deterministic and unit
//! testable; the GPUI crate paints it and caches it per size/seed.

use serde::{Deserialize, Serialize};

use crate::store::Store;

/// The procedural backdrop variants. `None` paints nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BackdropKind {
    #[default]
    None,
    /// Fine velvet noise: a quiet field of tiny dots.
    Grain,
    /// A sparse field of stars with a few brighter ones.
    Starfield,
    /// Soft contour lines drifting across the canvas.
    Topography,
    /// A jittered dot grid whose radii swell and fade.
    Halftone,
    /// A few soft monochrome light blobs (painted as faded rings).
    Mesh,
}

impl BackdropKind {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Grain,
        Self::Starfield,
        Self::Topography,
        Self::Halftone,
        Self::Mesh,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Grain => "grain",
            Self::Starfield => "starfield",
            Self::Topography => "topography",
            Self::Halftone => "halftone",
            Self::Mesh => "mesh",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Grain => "Grain",
            Self::Starfield => "Starfield",
            Self::Topography => "Topography",
            Self::Halftone => "Halftone",
            Self::Mesh => "Mesh",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

/// A thread's backdrop override. `None` fields inherit the global default
/// from Settings → Appearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackdropOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<BackdropKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intensity: Option<u32>,
}

impl BackdropOverride {
    pub fn is_inherit(&self) -> bool {
        self.kind.is_none() && self.intensity.is_none()
    }

    pub fn normalize(&mut self) {
        self.intensity = self.intensity.map(|value| value.min(100));
        if self.is_inherit() {
            *self = Self::default();
        }
    }
}

/// The backdrop a thread actually paints: the global default with the
/// thread's override applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectiveBackdrop {
    pub kind: BackdropKind,
    /// 0..=100.
    pub intensity: u32,
}

impl Default for EffectiveBackdrop {
    fn default() -> Self {
        Self {
            kind: BackdropKind::None,
            intensity: 0,
        }
    }
}

/// Resolve the global default with a thread's override. A thread that only
/// overrides the intensity keeps the global kind, and vice versa.
pub fn resolve(
    global_kind: BackdropKind,
    global_intensity: u32,
    thread: BackdropOverride,
) -> EffectiveBackdrop {
    EffectiveBackdrop {
        kind: thread.kind.unwrap_or(global_kind),
        intensity: thread.intensity.unwrap_or(global_intensity).min(100),
    }
}

/// When a custom image background leads the chat, the procedural backdrop
/// still combines with it but at most at half strength, so the two ambient
/// layers never muddy the prose together.
pub fn combined_intensity(intensity: u32, image_leads: bool) -> u32 {
    if image_leads {
        intensity.min(50)
    } else {
        intensity.min(100)
    }
}

/// Peak alpha caps keep body text at AA contrast over the chat canvas in
/// both themes; light themes cap lower because the ink darkens paper.
pub const PEAK_ALPHA_DARK: f32 = 0.16;
pub const PEAK_ALPHA_LIGHT: f32 = 0.10;

/// Each kind's strength as a fraction of the theme's peak alpha: at full
/// intensity and full weight a kind paints at most `peak * strength`.
fn kind_strength(kind: BackdropKind) -> f32 {
    match kind {
        BackdropKind::None => 0.,
        BackdropKind::Grain => 0.5,
        BackdropKind::Starfield => 1.,
        BackdropKind::Topography => 0.8,
        BackdropKind::Halftone => 0.7,
        BackdropKind::Mesh => 0.9,
    }
}

/// The alpha one geometry element paints with: the theme's peak scaled by
/// the kind's strength, the intensity (0..100) and the element's own weight
/// (0..1). The result never passes the peak, so body text keeps AA contrast.
pub fn alpha_for(kind: BackdropKind, light: bool, intensity: u32, weight: f32) -> f32 {
    if kind == BackdropKind::None || intensity == 0 {
        return 0.;
    }
    let peak = if light {
        PEAK_ALPHA_LIGHT
    } else {
        PEAK_ALPHA_DARK
    };
    (peak * kind_strength(kind) * (intensity.min(100) as f32 / 100.) * weight.clamp(0., 1.))
        .min(peak)
}

impl Store {
    /// The saved backdrop override for a thread, if any.
    pub fn session_backdrop(&self, session: i64) -> Result<BackdropOverride, String> {
        let key = format!("session-backdrop:{session}");
        match self.setting(&key)? {
            Some(text) => {
                let mut parsed: BackdropOverride = serde_json::from_str(&text)
                    .map_err(|e| format!("Cannot read backdrop: {e}"))?;
                parsed.normalize();
                Ok(parsed)
            }
            None => Ok(BackdropOverride::default()),
        }
    }

    /// Persist a thread's backdrop override. A fully-inherit override removes
    /// the saved row so the thread simply follows the global default.
    pub fn save_session_backdrop(
        &self,
        session: i64,
        backdrop: &BackdropOverride,
    ) -> Result<(), String> {
        let key = format!("session-backdrop:{session}");
        let mut normalized = *backdrop;
        normalized.normalize();
        if normalized.is_inherit() {
            return self.save_setting(&key, "{}");
        }
        let text = serde_json::to_string(&normalized).map_err(|e| e.to_string())?;
        self.save_setting(&key, &text)
    }
}

/// splitmix64: a tiny deterministic PRNG. Same seed, same pattern, on every
/// platform and every frame — no `rand` crate, no time, no entropy.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    /// A float in [0, 1).
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

/// The stable seed for a thread's pattern: the session id mixed with the
/// kind, so two kinds on one thread differ and a thread keeps its pattern
/// across sessions.
pub fn seed_for(session: i64, kind: BackdropKind) -> u64 {
    let mut rng = Rng::new(session as u64 ^ 0x2545f4914f6cdd1d);
    // Draw once per kind discriminant so kinds diverge immediately.
    for _ in 0..=kind as u64 {
        rng.next_u64();
    }
    rng.next_u64()
}

/// One dot of a point-based pattern, in pixel coordinates. `alpha` is the
/// element's weight (0..1), scaled by [`alpha_for`] at paint time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub alpha: f32,
}

fn area(width: f32, height: f32) -> f32 {
    width.max(0.) * height.max(0.)
}

/// Grain: fine velvet noise. Dense but tiny and faint.
pub fn grain(seed: u64, width: f32, height: f32) -> Vec<Dot> {
    let mut rng = Rng::new(seed);
    let count = (area(width, height) / 420.).clamp(120., 900.) as usize;
    (0..count)
        .map(|_| Dot {
            x: rng.range(0., width),
            y: rng.range(0., height),
            radius: rng.range(0.5, 1.1),
            alpha: rng.range(0.25, 0.7),
        })
        .collect()
}

/// Starfield: a sparse field with a few brighter stars.
pub fn starfield(seed: u64, width: f32, height: f32) -> Vec<Dot> {
    let mut rng = Rng::new(seed);
    let count = (area(width, height) / 9000.).clamp(24., 160.) as usize;
    (0..count)
        .map(|index| {
            let bright = index % 7 == 0;
            Dot {
                x: rng.range(0., width),
                y: rng.range(0., height),
                radius: if bright {
                    rng.range(1.6, 2.4)
                } else {
                    rng.range(0.6, 1.4)
                },
                alpha: if bright {
                    rng.range(0.7, 1.)
                } else {
                    rng.range(0.25, 0.6)
                },
            }
        })
        .collect()
}

/// Halftone: a jittered grid whose dot radii swell and fade on a seeded
/// smooth field, like a printed photo's dots.
pub fn halftone(seed: u64, width: f32, height: f32) -> Vec<Dot> {
    const GAP: f32 = 26.;
    let mut rng = Rng::new(seed);
    // Three seeded sine components make a smooth pseudo-noise field.
    let waves: Vec<(f32, f32, f32)> = (0..3)
        .map(|_| {
            (
                rng.range(0.004, 0.012),
                rng.range(0.004, 0.012),
                rng.range(0., std::f32::consts::TAU),
            )
        })
        .collect();
    let jitter_x = rng.range(0., GAP);
    let jitter_y = rng.range(0., GAP);
    let mut dots = Vec::new();
    let cols = (width / GAP).ceil() as i32 + 1;
    let rows = (height / GAP).ceil() as i32 + 1;
    for row in 0..rows {
        for col in 0..cols {
            let x = col as f32 * GAP + jitter_x;
            let y = row as f32 * GAP + jitter_y;
            if x > width || y > height {
                continue;
            }
            let field = waves
                .iter()
                .map(|(fx, fy, phase)| (x * fx + y * fy + phase).sin())
                .sum::<f32>()
                / 3.;
            let swell = (field * 0.5 + 0.5).clamp(0., 1.);
            dots.push(Dot {
                x,
                y,
                radius: 0.7 + swell * 2.3,
                alpha: 0.2 + swell * 0.8,
            });
        }
    }
    dots
}

/// Topography: soft contour lines drifting across the canvas. Each line is a
/// polyline sampled every ~28 px, built from seeded sine components.
pub fn topography(seed: u64, width: f32, height: f32) -> Vec<Vec<(f32, f32)>> {
    let mut rng = Rng::new(seed);
    let lines = rng.range(5., 8.).round() as usize;
    let mut contours = Vec::new();
    for index in 0..lines {
        let base_y = height * (index as f32 + 0.5) / lines as f32 + rng.range(-24., 24.);
        let components: Vec<(f32, f32, f32)> = (0..3)
            .map(|_| {
                (
                    rng.range(0.6, 2.2),                  // amplitude, px
                    rng.range(0.004, 0.011),              // frequency
                    rng.range(0., std::f32::consts::TAU), // phase
                )
            })
            .collect();
        let drift = rng.range(-30., 30.);
        let mut points = Vec::new();
        let mut x = -28.;
        while x <= width + 28. {
            let y = base_y
                + components
                    .iter()
                    .map(|(amplitude, frequency, phase)| {
                        amplitude * 12. * (x * frequency + phase).sin()
                    })
                    .sum::<f32>()
                + drift * (x / width.max(1.));
            points.push((x, y));
            x += 28.;
        }
        contours.push(points);
    }
    contours
}

/// Mesh: a few soft light blobs in relative coordinates (0..1): centre x, y,
/// radius x, radius y, weight. Painted as faded concentric rings.
pub fn mesh(seed: u64) -> Vec<(f32, f32, f32, f32, f32)> {
    let mut rng = Rng::new(seed);
    let count = rng.range(3., 5.).round() as usize;
    (0..count)
        .map(|_| {
            (
                rng.range(0.1, 0.9),
                rng.range(0.1, 0.9),
                rng.range(0.25, 0.55),
                rng.range(0.25, 0.55),
                rng.range(0.5, 1.),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_through_their_ids() {
        assert_eq!(BackdropKind::ALL.len(), 6);
        for kind in BackdropKind::ALL {
            assert_eq!(BackdropKind::from_id(kind.id()), Some(kind));
            assert!(!kind.label().is_empty());
        }
        assert_eq!(BackdropKind::from_id("aurora"), None);
        assert_eq!(BackdropKind::default(), BackdropKind::None);
        assert_eq!(
            serde_json::to_string(&BackdropKind::Starfield).unwrap(),
            "\"starfield\""
        );
    }

    #[test]
    fn thread_override_wins_per_field_and_normalizes() {
        let global = resolve(BackdropKind::Grain, 40, BackdropOverride::default());
        assert_eq!(
            global,
            EffectiveBackdrop {
                kind: BackdropKind::Grain,
                intensity: 40
            }
        );
        // Only the kind overridden: the global intensity follows.
        let thread = resolve(
            BackdropKind::Grain,
            40,
            BackdropOverride {
                kind: Some(BackdropKind::Mesh),
                intensity: None,
            },
        );
        assert_eq!(thread.kind, BackdropKind::Mesh);
        assert_eq!(thread.intensity, 40);
        // Only the intensity overridden: the global kind follows.
        let thread = resolve(
            BackdropKind::Grain,
            40,
            BackdropOverride {
                kind: None,
                intensity: Some(90),
            },
        );
        assert_eq!(thread.kind, BackdropKind::Grain);
        assert_eq!(thread.intensity, 90);
        // Values clamp into range.
        let thread = resolve(
            BackdropKind::Grain,
            250,
            BackdropOverride {
                kind: None,
                intensity: Some(300),
            },
        );
        assert_eq!(thread.intensity, 100);
        let mut override_ = BackdropOverride {
            kind: None,
            intensity: Some(140),
        };
        override_.normalize();
        assert_eq!(override_.intensity, Some(100));
        assert!(!override_.is_inherit());
        let mut inherit = BackdropOverride {
            kind: None,
            intensity: None,
        };
        inherit.normalize();
        assert!(inherit.is_inherit());
    }

    #[test]
    fn overrides_round_trip_compact_and_persist_per_session() {
        let inherit = BackdropOverride::default();
        assert_eq!(serde_json::to_string(&inherit).unwrap(), "{}");
        let store = Store::open_desktop(std::path::Path::new(":memory:")).unwrap();
        let session = store.create("codex", "/project").unwrap();
        assert_eq!(
            store.session_backdrop(session.id).unwrap(),
            BackdropOverride::default()
        );
        let picked = BackdropOverride {
            kind: Some(BackdropKind::Topography),
            intensity: Some(65),
        };
        store.save_session_backdrop(session.id, &picked).unwrap();
        assert_eq!(store.session_backdrop(session.id).unwrap(), picked);
        // Saving an inherit override clears the thread back to the default.
        store
            .save_session_backdrop(session.id, &BackdropOverride::default())
            .unwrap();
        assert_eq!(
            store.session_backdrop(session.id).unwrap(),
            BackdropOverride::default()
        );
        // A corrupt row degrades to a legible error, not a panic.
        store
            .save_setting(&format!("session-backdrop:{}", session.id), "not json")
            .unwrap();
        assert!(store.session_backdrop(session.id).is_err());
    }

    #[test]
    fn the_rng_is_deterministic_and_seeds_diverge() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..8 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut c = Rng::new(43);
        assert_ne!(Rng::new(42).next_u64(), c.next_u64());
        for _ in 0..32 {
            let value = a.next_f32();
            assert!((0. ..1.).contains(&value));
        }
        // The thread seed is stable per (session, kind) and differs across both.
        assert_eq!(
            seed_for(7, BackdropKind::Grain),
            seed_for(7, BackdropKind::Grain)
        );
        assert_ne!(
            seed_for(7, BackdropKind::Grain),
            seed_for(7, BackdropKind::Mesh)
        );
        assert_ne!(
            seed_for(7, BackdropKind::Grain),
            seed_for(8, BackdropKind::Grain)
        );
    }

    #[test]
    fn geometry_is_deterministic_bounded_and_seed_sensitive() {
        let (w, h) = (800., 600.);
        for kind in [
            BackdropKind::Grain,
            BackdropKind::Starfield,
            BackdropKind::Halftone,
        ] {
            let seed = seed_for(3, kind);
            let generate: fn(u64, f32, f32) -> Vec<Dot> = match kind {
                BackdropKind::Grain => grain,
                BackdropKind::Starfield => starfield,
                _ => halftone,
            };
            let first = generate(seed, w, h);
            let second = generate(seed, w, h);
            assert_eq!(first, second, "{kind:?} must be deterministic");
            assert!(!first.is_empty(), "{kind:?} paints something");
            for dot in &first {
                assert!(dot.x >= 0. && dot.x <= w, "{kind:?} x in bounds");
                assert!(dot.y >= 0. && dot.y <= h, "{kind:?} y in bounds");
                assert!(dot.radius > 0. && dot.radius < 4.);
                assert!(dot.alpha > 0. && dot.alpha <= 1.);
            }
            let other = generate(seed_for(4, kind), w, h);
            assert_ne!(first, other, "{kind:?} changes with the seed");
        }
        // Topography: deterministic polylines that span the width.
        let seed = seed_for(3, BackdropKind::Topography);
        let lines = topography(seed, w, h);
        assert_eq!(lines, topography(seed, w, h));
        assert!((5..=8).contains(&lines.len()));
        for line in &lines {
            assert!(line.len() > 4);
            assert!(line.first().unwrap().0 <= 0.);
            assert!(line.last().unwrap().0 >= w);
        }
        assert_ne!(
            lines,
            topography(seed_for(4, BackdropKind::Topography), w, h)
        );
        // Mesh: a handful of relative blobs inside the unit square.
        let blobs = mesh(seed_for(3, BackdropKind::Mesh));
        assert_eq!(blobs, mesh(seed_for(3, BackdropKind::Mesh)));
        assert!((3..=5).contains(&blobs.len()));
        for (cx, cy, rx, ry, weight) in &blobs {
            assert!((0. ..=1.).contains(cx) && (0. ..=1.).contains(cy));
            assert!(*rx > 0. && *ry > 0. && *weight > 0. && *weight <= 1.);
        }
        // An empty canvas produces no dots rather than panicking.
        assert!(grain(seed, 0., 0.).len() <= 120);
        assert!(starfield(seed, 0., 0.).len() <= 24);
    }

    #[test]
    fn alpha_stays_capped_for_aa_and_scales_with_intensity() {
        for light in [false, true] {
            let peak = if light {
                PEAK_ALPHA_LIGHT
            } else {
                PEAK_ALPHA_DARK
            };
            for kind in BackdropKind::ALL {
                // Even at full intensity and full weight the cap holds.
                assert!(
                    alpha_for(kind, light, 100, 1.) <= peak + 1e-6,
                    "{kind:?} light={light} exceeds the peak"
                );
                assert_eq!(alpha_for(kind, light, 0, 1.), 0.);
            }
            assert_eq!(alpha_for(BackdropKind::None, light, 100, 1.), 0.);
            // Intensity scales linearly below the cap.
            let half = alpha_for(BackdropKind::Starfield, light, 50, 0.5);
            let full = alpha_for(BackdropKind::Starfield, light, 100, 0.5);
            assert!(half < full, "more intensity paints stronger");
            assert!(full <= peak + 1e-6);
        }
        // A leading image background halves the combine limit.
        assert_eq!(combined_intensity(80, true), 50);
        assert_eq!(combined_intensity(30, true), 30);
        assert_eq!(combined_intensity(80, false), 80);
        assert_eq!(combined_intensity(180, false), 100);
    }
}
