use super::*;
use crate::library::Edge;

use egui::epaint::CubicBezierShape;

fn curve(a: Rect, b: Rect, paired: bool) -> CubicBezierShape {
    let delta = b.center() - a.center();
    let gap = delta.abs() - (a.size() + b.size()) * 0.5;
    // Face the clear corridor between cards. Overlapping cards route around a shared side.
    let horizontal = gap.x >= gap.y;
    let (axis, clearance) = if horizontal {
        (vec2(delta.x.signum(), 0.), gap.x)
    } else {
        (vec2(0., delta.y.signum()), gap.y)
    };
    let offset = if paired {
        axis.rot90() * (a.size().min(b.size()).min_elem() * 0.18).min(12.)
    } else {
        Vec2::ZERO
    };
    let (start, end, out, arrival, reach) = if clearance > 0. {
        let start = a.center() + axis * a.size() * 0.5 + offset;
        let end = b.center() - axis * b.size() * 0.5 + offset;
        let reach = (clearance * 0.5 + delta.dot(axis.rot90()).abs() * 0.15).min(clearance * 0.8);
        (start, end, axis, axis, reach)
    } else {
        let side = axis.rot90();
        let start = a.center() + side * a.size() * 0.5;
        let end = b.center() + side * b.size() * 0.5;
        let reach = (delta.length() * 0.4).clamp(40., 96.);
        (start, end, side, -side, reach)
    };
    CubicBezierShape::from_points_stroke(
        [start, start + out * reach, end - arrival * reach, end],
        false,
        Color32::TRANSPARENT,
        Stroke::new(1.8_f32, ACCENT),
    )
}

fn near(line: &CubicBezierShape, p: Pos2) -> bool {
    if !Rect::from_points(&line.points).expand(7.).contains(p) {
        return false;
    }
    let mut prev = line.points[0];
    let mut hit = false;
    line.for_each_flattened_with_t(0.35, &mut |next, _| {
        let d = next - prev;
        let t = ((p - prev).dot(d) / d.length_sq().max(0.0001)).clamp(0., 1.);
        hit |= (prev + d * t).distance_sq(p) < 49.;
        prev = next;
    });
    hit
}
fn draw(p: &Painter, mut line: CubicBezierShape, hot: bool) {
    let [start, _, control, tip] = line.points;
    let color = if hot { PAPER } else { ACCENT };
    if hot {
        line.stroke = Stroke::new(2.5_f32, color).into();
    }
    let dir = (tip - control).normalized();
    let base = tip - dir * 9.;
    let side = dir.rot90() * 4.;
    p.add(line);
    p.circle_filled(start, 3., color);
    p.add(Shape::convex_polygon(
        vec![tip, base + side, base - side],
        color,
        Stroke::NONE,
    ));
}
impl Desktop {
    pub(super) fn change_edge(&mut self, ctx: &Context, pair: (usize, usize), connected: bool) {
        let edge = Edge {
            board: self.board_id,
            source: self.entries[pair.0].card.item.id,
            target: self.entries[pair.1].card.item.id,
        };
        if let Err(e) = self.library.set_edge(edge, connected) {
            self.notify(ctx, e);
            return;
        }
        // Loaded in source/target order; keep it for reverse-link lookups.
        match (connected, self.edges.binary_search(&pair)) {
            (true, Err(index)) => self.edges.insert(index, pair),
            (false, Ok(index)) => {
                self.edges.remove(index);
            }
            _ => {}
        }
        ctx.request_repaint();
    }
    pub(super) fn wires(&mut self, r: &Response, p: &Painter) {
        let rect = |i: usize| self.entries[i].rect(&self.camera);
        let pointer = r
            .hover_pos()
            .filter(|&pos| !self.confirm && self.drag.is_none() && self.hit(pos).is_none());
        let mut hovered = None;
        for &(i, j) in &self.edges {
            let (a, b) = (rect(i), rect(j));
            if !a.union(b).expand(100.).intersects(r.rect) {
                continue;
            }
            let points = curve(a, b, self.edges.binary_search(&(j, i)).is_ok());
            let hot = pointer.is_some_and(|pos| near(&points, pos));
            if hot {
                hovered = Some((i, j));
            }
            draw(p, points, hot);
        }
        if let Some(Drag::Link(i)) = self.drag
            && let Some(pos) = r.interact_pointer_pos()
        {
            let target = self.hit(pos).filter(|&j| j != i);
            let b = target
                .map(rect)
                .unwrap_or_else(|| Rect::from_center_size(pos, Vec2::ZERO));
            let paired = target.is_some_and(|j| self.edges.binary_search(&(j, i)).is_ok());
            draw(p, curve(rect(i), b, paired), false);
        }
        if let Some(pair) = hovered {
            r.ctx.set_cursor_icon(CursorIcon::PointingHand);
            if r.secondary_clicked() {
                self.change_edge(&r.ctx, pair, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opposite_arrows_have_distinct_hit_targets() {
        let a = Rect::from_center_size(pos2(-300., 40.), vec2(120., 90.));
        let b = Rect::from_center_size(pos2(100., 40.), vec2(120., 90.));
        let line = curve(a, b, true);
        assert_eq!(line.points[0].x, a.right());
        assert_eq!(line.points[3].x, b.left());
        assert!(near(&line, line.sample(0.5)));
        assert!(!near(&curve(b, a, true), line.sample(0.5)));
    }
    #[test]
    fn ports_are_normal_to_card_edges_and_hit_testing_tracks_the_s_curve() {
        let a = Rect::from_center_size(Pos2::ZERO, vec2(100., 80.));
        for d in [vec2(360., 180.), vec2(-150., -360.)] {
            let b = a.translate(d);
            let line = curve(a, b, false);
            let [start, c1, c2, end] = line.points;
            if d.x > 0. {
                assert_eq!((start, end), (a.right_center(), b.left_center()));
                assert_eq!(c1.y, start.y);
                assert_eq!(c2.y, end.y);
            } else {
                assert_eq!((start, end), (a.center_top(), b.center_bottom()));
                assert_eq!(c1.x, start.x);
                assert_eq!(c2.x, end.x);
            }
            assert!(near(&line, line.sample(0.25)));
            assert!(!near(&line, start + (end - start) * 0.25));
        }
    }
}
