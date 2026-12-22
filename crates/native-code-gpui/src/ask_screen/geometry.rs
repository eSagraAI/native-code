//! Physical-pixel geometry for Ask the screen.
//!
//! The frozen desktop, the selection and every mouse sample live in Windows
//! physical pixels. A monitor window converts to/from its local GPUI logical
//! pixels with that monitor's own DPI scale, so multi-monitor setups with
//! mixed scaling stay aligned.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PhysicalPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PhysicalRect {
    pub(crate) const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(crate) fn from_points(a: PhysicalPoint, b: PhysicalPoint) -> Self {
        let x = a.x.min(b.x);
        let y = a.y.min(b.y);
        Self {
            x,
            y,
            width: a.x.max(b.x).saturating_sub(x),
            height: a.y.max(b.y).saturating_sub(y),
        }
    }

    pub(crate) fn right(&self) -> i32 {
        self.x.saturating_add(self.width)
    }

    pub(crate) fn bottom(&self) -> i32 {
        self.y.saturating_add(self.height)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub(crate) fn contains(&self, point: PhysicalPoint) -> bool {
        point.x >= self.x && point.x < self.right() && point.y >= self.y && point.y < self.bottom()
    }

    pub(crate) fn intersect(&self, other: &Self) -> Option<Self> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        (right > x && bottom > y).then(|| Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    /// Translates the rectangle as far as possible toward `delta` without
    /// leaving `bounds`.
    pub(crate) fn translated_clamped(&self, dx: i32, dy: i32, bounds: &Self) -> Option<Self> {
        let rect = self.intersect(bounds)?;
        let min_x = bounds.x;
        let max_x = bounds.right().saturating_sub(rect.width);
        let min_y = bounds.y;
        let max_y = bounds.bottom().saturating_sub(rect.height);
        Some(Self {
            x: rect.x.saturating_add(dx).clamp(min_x, max_x.max(min_x)),
            y: rect.y.saturating_add(dy).clamp(min_y, max_y.max(min_y)),
            ..rect
        })
    }

    pub(crate) fn to_logical(self, monitor: &MonitorGeometry) -> LogicalRect {
        LogicalRect {
            x: (self.x - monitor.x) as f32 / monitor.scale,
            y: (self.y - monitor.y) as f32 / monitor.scale,
            width: self.width as f32 / monitor.scale,
            height: self.height as f32 / monitor.scale,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct MonitorGeometry {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

impl MonitorGeometry {
    pub(crate) fn new(rect: PhysicalRect, scale: f32) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
            scale: if scale.is_finite() && scale > 0. {
                scale
            } else {
                1.
            },
        }
    }

    pub(crate) fn physical(&self) -> PhysicalRect {
        PhysicalRect::new(self.x, self.y, self.width, self.height)
    }

    pub(crate) fn logical_width(&self) -> f32 {
        self.width as f32 / self.scale
    }

    pub(crate) fn logical_height(&self) -> f32 {
        self.height as f32 / self.scale
    }

    pub(crate) fn contains(&self, point: PhysicalPoint) -> bool {
        self.physical().contains(point)
    }

    /// Window-local logical pixels → global physical pixels.
    pub(crate) fn to_physical(self, logical_x: f32, logical_y: f32) -> PhysicalPoint {
        PhysicalPoint {
            x: self.x + (logical_x * self.scale).round() as i32,
            y: self.y + (logical_y * self.scale).round() as i32,
        }
    }

    /// Global physical pixels → window-local logical pixels.
    pub(crate) fn to_logical(self, point: PhysicalPoint) -> (f32, f32) {
        (
            (point.x - self.x) as f32 / self.scale,
            (point.y - self.y) as f32 / self.scale,
        )
    }
}

pub(crate) const MIN_SELECTION_PX: i32 = 4;
pub(crate) const HANDLE_TOLERANCE_PX: i32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResizeAnchor {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hit {
    New,
    Inside,
    Handle(ResizeAnchor),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drag {
    New {
        anchor: PhysicalPoint,
    },
    Move {
        start: PhysicalPoint,
        rect: PhysicalRect,
    },
    Resize {
        anchor: ResizeAnchor,
        start_rect: PhysicalRect,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionState {
    pub bounds: PhysicalRect,
    pub selection: Option<PhysicalRect>,
    pub drag: Option<Drag>,
}

impl SelectionState {
    pub(crate) fn new(bounds: PhysicalRect) -> Self {
        Self {
            bounds,
            selection: None,
            drag: None,
        }
    }

    pub(crate) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Whether a selection is large enough to encode and send.
    pub(crate) fn can_confirm(&self) -> bool {
        self.selection
            .is_some_and(|rect| rect.width >= MIN_SELECTION_PX && rect.height >= MIN_SELECTION_PX)
    }

    fn clamp_point(&self, point: PhysicalPoint) -> PhysicalPoint {
        PhysicalPoint {
            x: point
                .x
                .clamp(self.bounds.x, self.bounds.right().max(self.bounds.x)),
            y: point
                .y
                .clamp(self.bounds.y, self.bounds.bottom().max(self.bounds.y)),
        }
    }

    pub(crate) fn pointer_down(&mut self, point: PhysicalPoint, tolerance: i32) -> bool {
        if self.bounds.is_empty() {
            return false;
        }
        let point = self.clamp_point(point);
        let hit = self
            .selection
            .map_or(Hit::New, |rect| hit_test(rect, point, tolerance));
        let before = (self.selection, self.drag);
        match hit {
            Hit::Handle(anchor) => {
                self.drag = Some(Drag::Resize {
                    anchor,
                    start_rect: self.selection.unwrap_or_default(),
                });
            }
            Hit::Inside => {
                self.drag = Some(Drag::Move {
                    start: point,
                    rect: self.selection.unwrap_or_default(),
                });
            }
            Hit::New => {
                self.selection = None;
                self.drag = Some(Drag::New { anchor: point });
            }
        }
        before != (self.selection, self.drag)
    }

    pub(crate) fn pointer_move(&mut self, point: PhysicalPoint) -> bool {
        let Some(drag) = self.drag else {
            return false;
        };
        let point = self.clamp_point(point);
        let next = match drag {
            Drag::New { anchor } => {
                let rect = PhysicalRect::from_points(anchor, point);
                rect.intersect(&self.bounds)
            }
            Drag::Move { start, rect } => rect
                .translated_clamped(point.x - start.x, point.y - start.y, &self.bounds)
                .or(Some(rect)),
            Drag::Resize { anchor, start_rect } => {
                Some(resize_rect(start_rect, anchor, point, &self.bounds))
            }
        };
        if next.is_some() && next != self.selection {
            self.selection = next;
            true
        } else {
            false
        }
    }

    pub(crate) fn pointer_up(&mut self, point: PhysicalPoint) -> bool {
        if self.drag.is_none() {
            return false;
        }
        let changed = self.pointer_move(point);
        self.drag = None;
        changed
    }

    pub(crate) fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

pub(crate) fn hit_test(selection: PhysicalRect, point: PhysicalPoint, tolerance: i32) -> Hit {
    let tolerance = tolerance.max(1);
    let near_left = (point.x - selection.x).abs() <= tolerance;
    let near_right = (point.x - selection.right()).abs() <= tolerance;
    let near_top = (point.y - selection.y).abs() <= tolerance;
    let near_bottom = (point.y - selection.bottom()).abs() <= tolerance;
    let within_x = point.x >= selection.x - tolerance && point.x <= selection.right() + tolerance;
    let within_y = point.y >= selection.y - tolerance && point.y <= selection.bottom() + tolerance;
    if within_x && within_y {
        match (near_left, near_right, near_top, near_bottom) {
            (true, _, true, _) => return Hit::Handle(ResizeAnchor::TopLeft),
            (_, true, true, _) => return Hit::Handle(ResizeAnchor::TopRight),
            (_, true, _, true) => return Hit::Handle(ResizeAnchor::BottomRight),
            (true, _, _, true) => return Hit::Handle(ResizeAnchor::BottomLeft),
            (true, _, _, _) => return Hit::Handle(ResizeAnchor::Left),
            (_, true, _, _) => return Hit::Handle(ResizeAnchor::Right),
            (_, _, true, _) => return Hit::Handle(ResizeAnchor::Top),
            (_, _, _, true) => return Hit::Handle(ResizeAnchor::Bottom),
            _ => {}
        }
    }
    if selection.contains(point) {
        Hit::Inside
    } else {
        Hit::New
    }
}

pub(crate) fn resize_rect(
    start: PhysicalRect,
    anchor: ResizeAnchor,
    pointer: PhysicalPoint,
    bounds: &PhysicalRect,
) -> PhysicalRect {
    let x = pointer.x.clamp(bounds.x, bounds.right().max(bounds.x));
    let y = pointer.y.clamp(bounds.y, bounds.bottom().max(bounds.y));
    let mut left = start.x;
    let mut right = start.right();
    let mut top = start.y;
    let mut bottom = start.bottom();
    match anchor {
        ResizeAnchor::TopLeft => {
            left = x;
            top = y;
        }
        ResizeAnchor::Top => top = y,
        ResizeAnchor::TopRight => {
            right = x;
            top = y;
        }
        ResizeAnchor::Right => right = x,
        ResizeAnchor::BottomRight => {
            right = x;
            bottom = y;
        }
        ResizeAnchor::Bottom => bottom = y,
        ResizeAnchor::BottomLeft => {
            left = x;
            bottom = y;
        }
        ResizeAnchor::Left => left = x,
    }
    PhysicalRect::from_points(
        PhysicalPoint { x: left, y: top },
        PhysicalPoint {
            x: right,
            y: bottom,
        },
    )
}

pub(crate) fn handle_points(selection: PhysicalRect) -> [(ResizeAnchor, PhysicalPoint); 8] {
    let cx = selection.x + selection.width / 2;
    let cy = selection.y + selection.height / 2;
    let left = selection.x;
    let right = selection.right();
    let top = selection.y;
    let bottom = selection.bottom();
    [
        (ResizeAnchor::TopLeft, PhysicalPoint { x: left, y: top }),
        (ResizeAnchor::Top, PhysicalPoint { x: cx, y: top }),
        (ResizeAnchor::TopRight, PhysicalPoint { x: right, y: top }),
        (ResizeAnchor::Right, PhysicalPoint { x: right, y: cy }),
        (
            ResizeAnchor::BottomRight,
            PhysicalPoint {
                x: right,
                y: bottom,
            },
        ),
        (ResizeAnchor::Bottom, PhysicalPoint { x: cx, y: bottom }),
        (
            ResizeAnchor::BottomLeft,
            PhysicalPoint { x: left, y: bottom },
        ),
        (ResizeAnchor::Left, PhysicalPoint { x: left, y: cy }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_normalize_negative_origins_and_clamp_to_virtual_bounds() {
        let bounds = PhysicalRect::new(-1920, -200, 4480, 1640);
        let rect = PhysicalRect::from_points(
            PhysicalPoint { x: 300, y: 200 },
            PhysicalPoint { x: -500, y: -80 },
        );
        assert_eq!(rect, PhysicalRect::new(-500, -80, 800, 280));
        let clamped = rect.intersect(&bounds).unwrap();
        assert_eq!(clamped, rect);
        let outside = PhysicalRect::new(-3000, -400, 500, 500);
        assert_eq!(outside.intersect(&bounds), None);
        assert_eq!(
            PhysicalRect::new(0, 0, 100, 100)
                .translated_clamped(-5000, 20, &bounds)
                .unwrap(),
            PhysicalRect::new(-1920, 20, 100, 100)
        );
    }

    #[test]
    fn mixed_dpi_monitors_map_physical_pixels_to_window_logical_coordinates() {
        let primary = MonitorGeometry::new(PhysicalRect::new(0, 0, 2560, 1440), 1.5);
        let secondary = MonitorGeometry::new(PhysicalRect::new(-1920, 0, 1920, 1080), 1.0);
        let top = MonitorGeometry::new(PhysicalRect::new(0, -1350, 1920, 1080), 1.25);
        assert!((primary.logical_width() - 1706.6667).abs() < 0.001);
        assert_eq!(primary.logical_height(), 960.);
        assert_eq!(
            (secondary.logical_width(), secondary.logical_height()),
            (1920., 1080.)
        );
        assert_eq!((top.logical_width(), top.logical_height()), (1536., 864.));

        let point = primary.to_physical(853.3333, 400.);
        assert_eq!(point, PhysicalPoint { x: 1280, y: 600 });
        let back = primary.to_logical(PhysicalPoint { x: 1280, y: 600 });
        assert!((back.0 - 853.3333).abs() < 0.01 && (back.1 - 400.).abs() < 0.01);

        let on_secondary = secondary.to_physical(100., 50.);
        assert_eq!(on_secondary, PhysicalPoint { x: -1820, y: 50 });
        let rect = PhysicalRect::new(-1820, 50, 300, 200).to_logical(&secondary);
        assert_eq!(
            rect,
            LogicalRect {
                x: 100.,
                y: 50.,
                width: 300.,
                height: 200.
            }
        );
        let rect = PhysicalRect::new(1280, 600, 300, 150).to_logical(&primary);
        assert!((rect.x - 853.3333).abs() < 0.001);
        assert_eq!((rect.y, rect.width, rect.height), (400., 200., 100.));
        assert!(primary.contains(PhysicalPoint { x: 0, y: 0 }));
        assert!(!secondary.contains(PhysicalPoint { x: 0, y: 0 }));
    }

    #[test]
    fn drag_creates_moves_resizes_and_redoes_a_selection() {
        let bounds = PhysicalRect::new(0, 0, 2000, 1200);
        let mut state = SelectionState::new(bounds);
        assert!(!state.can_confirm());

        // Drag from (100,100) to (500,400) creates the selection.
        state.pointer_down(PhysicalPoint { x: 100, y: 100 }, HANDLE_TOLERANCE_PX);
        assert!(state.pointer_move(PhysicalPoint { x: 400, y: 300 }));
        assert!(state.pointer_up(PhysicalPoint { x: 500, y: 400 }));
        assert_eq!(state.selection, Some(PhysicalRect::new(100, 100, 400, 300)));
        assert!(state.can_confirm());

        // Inside drag moves it, clamped to the virtual desktop.
        state.pointer_down(PhysicalPoint { x: 300, y: 200 }, HANDLE_TOLERANCE_PX);
        assert!(matches!(state.drag, Some(Drag::Move { .. })));
        state.pointer_move(PhysicalPoint { x: 330, y: 250 });
        state.pointer_up(PhysicalPoint { x: 330, y: 250 });
        assert_eq!(state.selection, Some(PhysicalRect::new(130, 150, 400, 300)));
        state.pointer_down(PhysicalPoint { x: 300, y: 250 }, HANDLE_TOLERANCE_PX);
        state.pointer_move(PhysicalPoint { x: 5000, y: 5000 });
        state.pointer_up(PhysicalPoint { x: 5000, y: 5000 });
        assert_eq!(
            state.selection,
            Some(PhysicalRect::new(1600, 900, 400, 300))
        );

        // Bottom-right handle resizes from the fixed top-left corner.
        state.pointer_down(PhysicalPoint { x: 2000, y: 1200 }, HANDLE_TOLERANCE_PX);
        assert!(matches!(
            state.drag,
            Some(Drag::Resize {
                anchor: ResizeAnchor::BottomRight,
                ..
            })
        ));
        state.pointer_up(PhysicalPoint { x: 1800, y: 1000 });
        assert_eq!(
            state.selection,
            Some(PhysicalRect::new(1600, 900, 200, 100))
        );

        // Top-left handle resizes from the fixed bottom-right corner.
        state.pointer_down(PhysicalPoint { x: 1600, y: 900 }, HANDLE_TOLERANCE_PX);
        assert!(matches!(
            state.drag,
            Some(Drag::Resize {
                anchor: ResizeAnchor::TopLeft,
                ..
            })
        ));
        state.pointer_up(PhysicalPoint { x: 1500, y: 850 });
        assert_eq!(
            state.selection,
            Some(PhysicalRect::new(1500, 850, 300, 150))
        );

        // Pressing outside starts a new selection (redo); a bare click clears it.
        state.pointer_down(PhysicalPoint { x: 50, y: 50 }, HANDLE_TOLERANCE_PX);
        assert_eq!(state.selection, None);
        assert!(matches!(state.drag, Some(Drag::New { .. })));
        state.pointer_up(PhysicalPoint { x: 50, y: 50 });
        assert_eq!(state.selection, None);
        assert!(!state.can_confirm());
    }

    #[test]
    fn tiny_selections_are_never_confirmable() {
        let mut state = SelectionState::new(PhysicalRect::new(0, 0, 100, 100));
        state.pointer_down(PhysicalPoint { x: 10, y: 10 }, HANDLE_TOLERANCE_PX);
        state.pointer_up(PhysicalPoint { x: 12, y: 14 });
        assert_eq!(state.selection, Some(PhysicalRect::new(10, 10, 2, 4)));
        assert!(!state.can_confirm());
        state.selection = None;
        state.drag = None;
        assert_eq!(state.selection, None);
        assert!(!state.dragging());
    }

    #[test]
    fn handles_cover_corners_and_edge_midpoints() {
        let selection = PhysicalRect::new(100, 100, 200, 100);
        let points = handle_points(selection);
        assert_eq!(points.len(), 8);
        for (anchor, point) in points {
            assert_eq!(
                hit_test(selection, point, HANDLE_TOLERANCE_PX),
                Hit::Handle(anchor)
            );
        }
        assert_eq!(
            hit_test(
                selection,
                PhysicalPoint { x: 200, y: 150 },
                HANDLE_TOLERANCE_PX
            ),
            Hit::Inside
        );
        assert_eq!(
            hit_test(
                selection,
                PhysicalPoint { x: 50, y: 50 },
                HANDLE_TOLERANCE_PX
            ),
            Hit::New
        );
    }
}
