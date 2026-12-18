use gpui::{
    AnyElement, BorderStyle, Bounds, Corners, Edges, Hsla, IntoElement, PathBuilder, Pixels,
    Styled, canvas, linear_color_stop, linear_gradient, point, quad, size, transparent_black,
};

const ARC_KAPPA: f32 = 0.552_284_8;

pub fn gradient_hairline(top: Hsla, bottom: Hsla, width: Pixels, radius: Pixels) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            paint_gradient_hairline(bounds, top, bottom, width, radius, window);
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

fn paint_gradient_hairline(
    bounds: Bounds<Pixels>,
    top: Hsla,
    bottom: Hsla,
    width: Pixels,
    radius: Pixels,
    window: &mut gpui::Window,
) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let stroke = f32::from(width);
    if !(w.is_finite() && h.is_finite() && stroke.is_finite() && w > 0.0 && h > 0.0 && stroke > 0.0)
    {
        return;
    }
    let fill = linear_gradient(
        180.,
        linear_color_stop(top, 0.),
        linear_color_stop(bottom, 1.),
    );
    if stroke * 2.0 >= w || stroke * 2.0 >= h {
        let radii = Corners::all(radius.max(Pixels::ZERO)).clamp_radii_for_quad_size(bounds.size);
        window.paint_quad(quad(
            bounds,
            radii,
            fill,
            Edges::default(),
            transparent_black(),
            BorderStyle::Solid,
        ));
        return;
    }
    let inset = width / 2.;
    let inner = Bounds::new(
        point(bounds.origin.x + inset, bounds.origin.y + inset),
        size(bounds.size.width - width, bounds.size.height - width),
    );
    let outer_radius = radius
        .max(Pixels::ZERO)
        .min(bounds.size.width / 2.)
        .min(bounds.size.height / 2.);
    let corner = (outer_radius - inset).max(Pixels::ZERO);
    let mut path = PathBuilder::stroke(width);
    rounded_rect(&mut path, inner, corner);
    if let Ok(path) = path.build() {
        window.paint_path(path, fill);
    }
}

fn rounded_rect(path: &mut PathBuilder, bounds: Bounds<Pixels>, radius: Pixels) {
    let r = radius
        .max(Pixels::ZERO)
        .min(bounds.size.width / 2.)
        .min(bounds.size.height / 2.);
    let (left, top) = (bounds.origin.x, bounds.origin.y);
    let (right, bottom) = (left + bounds.size.width, top + bounds.size.height);
    if r <= Pixels::ZERO {
        path.move_to(point(left, top));
        path.line_to(point(right, top));
        path.line_to(point(right, bottom));
        path.line_to(point(left, bottom));
        path.close();
        return;
    }
    let k = r * ARC_KAPPA;
    path.move_to(point(left + r, top));
    path.line_to(point(right - r, top));
    path.cubic_bezier_to(
        point(right, top + r),
        point(right - r + k, top),
        point(right, top + r - k),
    );
    path.line_to(point(right, bottom - r));
    path.cubic_bezier_to(
        point(right - r, bottom),
        point(right, bottom - r + k),
        point(right - r + k, bottom),
    );
    path.line_to(point(left + r, bottom));
    path.cubic_bezier_to(
        point(left, bottom - r),
        point(left + r - k, bottom),
        point(left, bottom - r + k),
    );
    path.line_to(point(left, top + r));
    path.cubic_bezier_to(
        point(left + r, top),
        point(left, top + r - k),
        point(left + r - k, top),
    );
    path.close();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;

    struct HairlineBox {
        width: f32,
        height: f32,
        stroke: f32,
        radius: f32,
    }

    impl gpui::Render for HairlineBox {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::ParentElement;
            gpui::div()
                .relative()
                .w(px(self.width))
                .h(px(self.height))
                .child(gradient_hairline(
                    Hsla::white().opacity(0.9),
                    Hsla::black().opacity(0.1),
                    px(self.stroke),
                    px(self.radius),
                ))
        }
    }

    #[gpui::test]
    fn gradient_hairline_emits_a_single_path_instead_of_clip_strips(cx: &mut gpui::TestAppContext) {
        use gpui::AppContext;
        let handle = cx.add_window(|_, _| HairlineBox {
            width: 200.0,
            height: 34.0,
            stroke: 1.0,
            radius: 8.0,
        });
        let (paths, quads) = cx
            .update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                (scene.paths.len(), scene.quads.len())
            })
            .expect("window is open");
        assert_eq!(paths, 1);
        assert_eq!(quads, 0);

        handle
            .update(cx, |view, _, cx| {
                view.height = 0.0;
                cx.notify();
            })
            .expect("window is open");
        let (paths, quads) = cx
            .update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                (scene.paths.len(), scene.quads.len())
            })
            .expect("window is open");
        assert_eq!(paths, 0);
        assert_eq!(quads, 0);

        handle
            .update(cx, |view, _, cx| {
                view.height = 2.0;
                view.stroke = 2.0;
                cx.notify();
            })
            .expect("window is open");
        let (paths, quads) = cx
            .update_window(handle.into(), |_, window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
                let scene = window.rendered_scene();
                (scene.paths.len(), scene.quads.len())
            })
            .expect("window is open");
        assert_eq!(paths, 0);
        assert!((1..=5).contains(&quads), "{quads}");
    }
}
