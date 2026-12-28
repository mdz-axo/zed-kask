#![forbid(unsafe_code)]
//! GPUI-only interaction kernel shared by the graph widgets.
//!
//! It owns the fit/zoom/pan coordinate math and a parameterized hit test.
//! Callers retain the policies that differ between their surfaces: whether fit
//! is capped at 1.0, zoom limits, hit radius, traversal order, and whether the
//! hit boundary is inclusive.
//!
//! ## Reference models
//!
//! - Project-local GPUI 2D viewport fit/zoom/pan and spatial hit-test kernel
//!   shared by `hkask-graph-widget` and `composition_panel::graph_widget`
//!   (no external `zk-ref-open` reference model adopted; passes Ousterhout's
//!   deletion test while two graph surfaces share the coordinate math).

use gpui::{Bounds, Pixels, Point, point, px};

/// Whether the fit scale is capped at 1.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitPolicy {
    /// `min(width_ratio, height_ratio)` with no upper cap.
    Uncapped,
    /// `min(width_ratio, height_ratio, 1.0)`.
    CapAtOne,
}

/// Zoom limits and scroll sensitivity for one graph surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomPolicy {
    pub min: f32,
    pub max: f32,
    pub scroll_factor: f32,
}

impl ZoomPolicy {
    #[must_use]
    pub const fn new(min: f32, max: f32, scroll_factor: f32) -> Self {
        Self {
            min,
            max,
            scroll_factor,
        }
    }

    #[must_use]
    pub fn clamp(self, zoom: f32) -> f32 {
        zoom.clamp(self.min, self.max)
    }
}

/// Which end of the node order wins when hit areas overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitOrder {
    Forward,
    Reverse,
}

/// Caller-owned hit-test policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitPolicy {
    pub radius: f32,
    pub order: HitOrder,
    pub inclusive: bool,
}

/// Compute the fit scale for a graph inside `bounds`.
///
/// A zero-sized graph returns 1.0 for [`FitPolicy::CapAtOne`], matching the
/// composition widget's legacy helper. [`FitPolicy::Uncapped`] keeps the raw
/// ratio, which is what the event widget's scroll path used before extraction.
#[must_use]
pub fn fit_scale(
    bounds: Bounds<Pixels>,
    graph_w: Pixels,
    graph_h: Pixels,
    policy: FitPolicy,
) -> f32 {
    let bw = bounds.size.width.as_f32();
    let bh = bounds.size.height.as_f32();
    let gw = graph_w.as_f32();
    let gh = graph_h.as_f32();
    match policy {
        FitPolicy::Uncapped => (bw / gw).min(bh / gh),
        FitPolicy::CapAtOne => {
            if gw <= 0.0 || gh <= 0.0 {
                1.0
            } else {
                (bw / gw).min(bh / gh).min(1.0)
            }
        }
    }
}

/// The fit+zoom+pan map: graph-space to screen-space.
///
/// Returns `(scale, origin_x, origin_y)` in raw pixels. A zero-sized graph
/// returns scale 1 at the bounds origin, matching both widgets' legacy
/// implementations.
#[must_use]
pub fn transform(
    bounds: Bounds<Pixels>,
    graph_w: Pixels,
    graph_h: Pixels,
    pan: Point<Pixels>,
    zoom: f32,
    fit_policy: FitPolicy,
) -> (f32, f32, f32) {
    let gw = graph_w.as_f32();
    let gh = graph_h.as_f32();
    if gw <= 0.0 || gh <= 0.0 {
        return (1.0, bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
    }
    let scale = fit_scale(bounds, graph_w, graph_h, fit_policy) * zoom;
    let ox =
        bounds.origin.x.as_f32() + (bounds.size.width.as_f32() - gw * scale) / 2.0 + pan.x.as_f32();
    let oy = bounds.origin.y.as_f32()
        + (bounds.size.height.as_f32() - gh * scale) / 2.0
        + pan.y.as_f32();
    (scale, ox, oy)
}

/// Convert a screen point to graph space using the same transform as paint.
#[must_use]
pub fn screen_to_graph(
    screen: Point<Pixels>,
    bounds: Bounds<Pixels>,
    graph_w: Pixels,
    graph_h: Pixels,
    pan: Point<Pixels>,
    zoom: f32,
    fit_policy: FitPolicy,
) -> Option<Point<Pixels>> {
    let (scale, ox, oy) = transform(bounds, graph_w, graph_h, pan, zoom, fit_policy);
    if scale <= 0.0 {
        return None;
    }
    Some(point(
        px((screen.x.as_f32() - ox) / scale),
        px((screen.y.as_f32() - oy) / scale),
    ))
}

/// Zoom about the cursor, returning the new zoom and pan when anything changed.
///
/// The graph point under the cursor stays fixed. `scroll_delta_y` is already
/// converted from scroll lines to pixels by the caller.
#[must_use]
pub fn zoom_about_cursor(
    bounds: Bounds<Pixels>,
    graph_w: Pixels,
    graph_h: Pixels,
    pan: Point<Pixels>,
    zoom: f32,
    cursor: Point<Pixels>,
    scroll_delta_y: f32,
    zoom_policy: ZoomPolicy,
    fit_policy: FitPolicy,
) -> Option<(f32, Point<Pixels>)> {
    let factor = 1.0 - scroll_delta_y * zoom_policy.scroll_factor;
    let new_zoom = zoom_policy.clamp(zoom * factor);
    if (new_zoom - zoom).abs() < 1e-4 {
        return None;
    }
    let (scale_old, ox_old, oy_old) = transform(bounds, graph_w, graph_h, pan, zoom, fit_policy);
    if scale_old <= 0.0 {
        return None;
    }
    let graph_x = (cursor.x.as_f32() - ox_old) / scale_old;
    let graph_y = (cursor.y.as_f32() - oy_old) / scale_old;
    let fit = fit_scale(bounds, graph_w, graph_h, fit_policy);
    let new_scale = fit * new_zoom;
    let center_offset_x = (bounds.size.width.as_f32() - graph_w.as_f32() * new_scale) / 2.0;
    let center_offset_y = (bounds.size.height.as_f32() - graph_h.as_f32() * new_scale) / 2.0;
    let new_pan_x =
        cursor.x.as_f32() - bounds.origin.x.as_f32() - center_offset_x - graph_x * new_scale;
    let new_pan_y =
        cursor.y.as_f32() - bounds.origin.y.as_f32() - center_offset_y - graph_y * new_scale;
    Some((new_zoom, point(px(new_pan_x), px(new_pan_y))))
}

/// Hit-test `nodes` in the requested order and return the original index.
#[must_use]
pub fn hit_test<I>(nodes: I, point: Point<Pixels>, policy: HitPolicy) -> Option<usize>
where
    I: IntoIterator<Item = Point<Pixels>>,
    I::IntoIter: DoubleEndedIterator + ExactSizeIterator,
{
    let gx = point.x.as_f32();
    let gy = point.y.as_f32();
    let radius_sq = policy.radius * policy.radius;
    let contains = |node: Point<Pixels>| {
        let dx = node.x.as_f32() - gx;
        let dy = node.y.as_f32() - gy;
        let distance_sq = dx * dx + dy * dy;
        if policy.inclusive {
            distance_sq <= radius_sq
        } else {
            distance_sq < radius_sq
        }
    };
    let mut iter = nodes.into_iter().enumerate();
    match policy.order {
        HitOrder::Forward => iter
            .find(|(_, node)| contains(*node))
            .map(|(index, _)| index),
        HitOrder::Reverse => iter
            .rev()
            .find(|(_, node)| contains(*node))
            .map(|(index, _)| index),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, size};

    fn p(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn bounds(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: p(x, y),
            size: size(px(width), px(height)),
        }
    }

    #[test]
    fn event_transform_matches_the_legacy_formula() {
        let bounds = bounds(10.0, 20.0, 800.0, 600.0);
        let (scale, ox, oy) = transform(
            bounds,
            px(400.0),
            px(300.0),
            p(5.0, -7.0),
            1.25,
            FitPolicy::Uncapped,
        );
        assert_eq!(scale, 2.5);
        assert_eq!(ox, -85.0);
        assert_eq!(oy, -62.0);
        let graph_point = screen_to_graph(
            p(100.0, 100.0),
            bounds,
            px(400.0),
            px(300.0),
            p(5.0, -7.0),
            1.25,
            FitPolicy::Uncapped,
        )
        .expect("graph point");
        assert!((graph_point.x.as_f32() - 74.0).abs() < 1e-4);
        assert!((graph_point.y.as_f32() - 64.8).abs() < 1e-4);
    }

    #[test]
    fn composition_transform_matches_the_legacy_formula() {
        let bounds = bounds(10.0, 20.0, 800.0, 600.0);
        let (scale, ox, oy) = transform(
            bounds,
            px(400.0),
            px(300.0),
            p(5.0, -7.0),
            1.25,
            FitPolicy::CapAtOne,
        );
        assert_eq!(scale, 1.25);
        assert_eq!(ox, 165.0);
        assert_eq!(oy, 125.5);
    }

    #[test]
    fn fit_policy_and_zero_sized_graphs_are_preserved() {
        let bounds = bounds(0.0, 0.0, 800.0, 600.0);
        assert_eq!(
            fit_scale(bounds, px(400.0), px(300.0), FitPolicy::Uncapped),
            2.0
        );
        assert_eq!(
            fit_scale(bounds, px(400.0), px(300.0), FitPolicy::CapAtOne),
            1.0
        );
        assert_eq!(
            fit_scale(bounds, px(0.0), px(300.0), FitPolicy::CapAtOne),
            1.0
        );
        assert_eq!(
            transform(
                bounds,
                px(0.0),
                px(300.0),
                p(0.0, 0.0),
                1.0,
                FitPolicy::Uncapped,
            ),
            (1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn zoom_about_cursor_preserves_the_anchor_for_both_policies() {
        let bounds = bounds(10.0, 20.0, 800.0, 600.0);
        let zoom_policy = ZoomPolicy::new(0.1, 4.0, 0.01);
        let (new_zoom, pan) = zoom_about_cursor(
            bounds,
            px(400.0),
            px(300.0),
            p(5.0, -7.0),
            1.25,
            p(100.0, 100.0),
            -100.0,
            zoom_policy,
            FitPolicy::Uncapped,
        )
        .expect("zoom changes");
        assert_eq!(new_zoom, 2.5);
        assert_eq!(pan, p(320.0, 206.0));

        let (_, composition_pan) = zoom_about_cursor(
            bounds,
            px(400.0),
            px(300.0),
            p(5.0, -7.0),
            1.25,
            p(100.0, 100.0),
            -100.0,
            ZoomPolicy::new(0.2, 4.0, 0.01),
            FitPolicy::CapAtOne,
        )
        .expect("zoom changes");
        assert_eq!(composition_pan, p(320.0, 206.0));
    }

    #[test]
    fn hit_order_and_inclusive_bounds_are_caller_policy() {
        let nodes = [p(0.0, 0.0), p(3.0, 0.0)];
        let forward = HitPolicy {
            radius: 5.0,
            order: HitOrder::Forward,
            inclusive: true,
        };
        assert_eq!(hit_test(nodes, p(0.0, 0.0), forward), Some(0));
        assert_eq!(
            hit_test(
                nodes,
                p(0.0, 0.0),
                HitPolicy {
                    order: HitOrder::Reverse,
                    ..forward
                },
            ),
            Some(1)
        );

        let boundary = [p(5.0, 0.0)];
        assert_eq!(
            hit_test(
                boundary,
                p(0.0, 0.0),
                HitPolicy {
                    radius: 5.0,
                    order: HitOrder::Forward,
                    inclusive: false,
                },
            ),
            None
        );
        assert_eq!(hit_test(boundary, p(0.0, 0.0), forward), Some(0));
        assert_eq!(
            hit_test(
                boundary,
                p(0.0, 0.0),
                HitPolicy {
                    radius: 2.0,
                    ..forward
                },
            ),
            None
        );
    }
}
