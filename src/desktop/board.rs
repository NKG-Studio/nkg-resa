use super::*;

mod wires;

pub(super) struct Camera {
    origin: Pos2,
    pub zoom: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            origin: Pos2::ZERO,
            zoom: 1.,
        }
    }
}
impl Camera {
    pub fn world(&self, p: Pos2) -> Pos2 {
        ((p - self.origin) / self.zoom).to_pos2()
    }
    fn screen(&self, p: Pos2) -> Pos2 {
        self.origin + p.to_vec2() * self.zoom
    }
    pub fn zoom_at(&mut self, p: Pos2, zoom: f32) {
        let anchor = self.world(p);
        self.zoom = zoom.clamp(0.001, 8.);
        self.origin = p - anchor.to_vec2() * self.zoom;
    }
    pub fn focus(&mut self, bounds: Rect, area: Rect) {
        self.zoom = if bounds.is_positive() {
            (area.size() / bounds.size()).min_elem().clamp(0.001, 1.)
        } else {
            1.
        };
        self.origin = area.center() - bounds.center().to_vec2() * self.zoom;
    }
    pub fn fit(&mut self, entries: &[Entry], area: Rect) {
        let bounds = entries
            .iter()
            .map(Entry::bounds)
            .reduce(Rect::union)
            .unwrap_or(Rect::from_center_size(Pos2::ZERO, Vec2::ZERO));
        self.focus(bounds, area);
    }
}
impl Entry {
    pub fn bounds(&self) -> Rect {
        let it = &self.card.item;
        let w = it.width as f32;
        let height = match it.kind.as_str() {
            "note" => w * 0.68,
            "file" => w * 0.42,
            _ => w / self.aspect,
        };
        Rect::from_min_size(pos2(it.x as f32, it.y as f32), vec2(w, height + 32.))
    }
    fn rect(&self, c: &Camera) -> Rect {
        let b = self.bounds();
        Rect::from_min_size(c.screen(b.min), b.size() * c.zoom)
    }
}

pub(super) enum Drag {
    Pan,
    Move(usize),
    Resize(usize),
    Orbit(usize),
    Link(usize),
}
fn over_handle(r: Rect, p: Pos2) -> bool {
    Rect::from_center_size(r.max, Vec2::splat(22.)).contains(p)
}

impl Desktop {
    fn hit(&self, p: Pos2) -> Option<usize> {
        if let Some(i) = self.selected {
            let r = self.entries[i].rect(&self.camera);
            if r.contains(p) || over_handle(r, p) {
                return Some(i);
            }
        }
        self.entries
            .iter()
            .rposition(|e| e.rect(&self.camera).contains(p))
    }
    fn gesture(&self, p: Pos2, pan: bool) -> Drag {
        if pan {
            return Drag::Pan;
        }
        let Some(i) = self.hit(p) else {
            return Drag::Pan;
        };
        if self.linking {
            return Drag::Link(i);
        }
        let entry = &self.entries[i];
        let r = entry.rect(&self.camera);
        if self.selected == Some(i) && over_handle(r, p) {
            Drag::Resize(i)
        } else if entry.card.item.kind == "model" && p.y > r.top() + 32. * self.camera.zoom {
            Drag::Orbit(i)
        } else {
            Drag::Move(i)
        }
    }
    fn interact_board(&mut self, r: &Response) {
        let ctx = &r.ctx;
        let hand = self.pan
            || ctx.input(|i| i.pointer.middle_down())
            || (!ctx.wants_keyboard_input() && ctx.input(|i| i.key_down(Key::Space)));
        if let Some(p) = r.hover_pos() {
            let dz = ctx.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.002).exp());
            if dz != 1. && self.drag.is_none() {
                self.camera.zoom_at(p, self.camera.zoom * dz);
            }
            match self.gesture(p, hand) {
                Drag::Link(_) => ctx.set_cursor_icon(CursorIcon::Crosshair),
                Drag::Resize(_) => ctx.set_cursor_icon(CursorIcon::ResizeNwSe),
                Drag::Orbit(_) => ctx.set_cursor_icon(CursorIcon::Grab),
                Drag::Move(_) => ctx.set_cursor_icon(CursorIcon::Move),
                Drag::Pan if hand => ctx.set_cursor_icon(CursorIcon::Grab),
                _ => {}
            }
        }
        if r.drag_started()
            && let Some(p) = ctx.input(|i| i.pointer.press_origin())
        {
            let drag = self.gesture(p, hand);
            if matches!(drag, Drag::Link(_)) && !r.drag_started_by(PointerButton::Primary) {
                return;
            }
            if let Drag::Move(i) | Drag::Resize(i) | Drag::Orbit(i) = drag
                && !self.select(ctx, Some(i))
            {
                return;
            }
            self.drag = Some(drag);
        }
        if r.dragged() {
            let d = r.drag_delta();
            let z = self.camera.zoom;
            match self.drag {
                Some(Drag::Link(_)) => {
                    ctx.set_cursor_icon(CursorIcon::Crosshair);
                }
                Some(Drag::Pan) => {
                    self.camera.origin += d;
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                }
                Some(Drag::Orbit(i)) => {
                    let a = &mut self.entries[i].angles;
                    a[0] -= d.x * 0.014;
                    a[1] = (a[1] + d.y * 0.014).clamp(-1.54, 1.54);
                    self.layout_dirty = true;
                    ctx.set_cursor_icon(CursorIcon::Grabbing);
                }
                Some(Drag::Move(i)) => {
                    let it = &mut self.entries[i].card.item;
                    it.x += (d.x / z) as f64;
                    it.y += (d.y / z) as f64;
                    self.layout_dirty = true;
                }
                Some(Drag::Resize(i)) => {
                    let w = &mut self.entries[i].card.item.width;
                    *w = (*w + (d.x / z) as f64).clamp(80., 4096.);
                    self.layout_dirty = true;
                }
                None => {}
            }
        }
        if self.drag.is_some()
            && (r.drag_stopped()
                || !ctx.input(|i| i.pointer.any_down())
                || !ctx.input(|i| i.focused))
        {
            if let Some(Drag::Link(i)) = self.drag
                && r.drag_stopped_by(PointerButton::Primary)
                && ctx.input(|i| i.focused)
                && let Some(p) = r.interact_pointer_pos()
                && ctx.layer_id_at(p) == Some(r.layer_id)
                && let Some(j) = self.hit(p)
                && i != j
            {
                self.change_edge(ctx, (i, j), true);
            }
            self.drag = None;
            self.save(ctx);
        }
        if r.clicked()
            && !hand
            && let Some(p) = r.interact_pointer_pos()
        {
            let hit = self.hit(p);
            if self.select(ctx, hit) && r.double_clicked() {
                if let Some(i) = hit {
                    if self.entries[i].card.item.kind == "model" {
                        self.entries[i].angles = ORBIT;
                        self.layout_dirty = true;
                        self.save(ctx);
                    } else {
                        self.inspector = true;
                        self.focus_note = true;
                    }
                } else {
                    self.add_note(ctx, self.camera.world(p));
                }
            }
        }
    }
    pub(super) fn board(&mut self, ui: &mut Ui) {
        let (rect, r) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if !self.confirm {
            self.interact_board(&r);
        }
        let p = ui.painter();
        let step = 28. * 2f32.powf(self.camera.zoom.log2().fract().rem_euclid(1.));
        let mut x = self.camera.origin.x.rem_euclid(step);
        while x < rect.right() {
            let mut y = self.camera.origin.y.rem_euclid(step);
            while y < rect.bottom() {
                p.circle_filled(pos2(x, y), 1., Color32::from_rgb(50, 52, 61));
                y += step;
            }
            x += step;
        }
        self.wires(&r, &p);
        if self.entries.is_empty() {
            let center = self.workspace(ui.ctx()).center();
            p.text(
                center - vec2(0., 25.),
                Align2::CENTER_CENTER,
                glyph::STACK,
                FontId::proportional(52.),
                MUTED,
            );
            p.text(
                center + vec2(0., 27.),
                Align2::CENTER_CENTER,
                "拖放素材到画布",
                FontId::proportional(17.),
                MUTED,
            );
        }
        let selected = self.selected;
        for i in (0..self.entries.len())
            .filter(|&i| Some(i) != selected)
            .chain(selected)
        {
            let e = &mut self.entries[i];
            let mut r = e.rect(&self.camera);
            if !rect.intersects(r) {
                continue;
            }
            let it = &e.card.item;
            let z = self.camera.zoom;
            if r.width() < 8. {
                p.rect_filled(r, RADIUS, MUTED);
                continue;
            }
            let mut texture = None;
            let mut status = None;
            if let Some(path) = &e.card.path {
                let px = (r.width() * ui.ctx().pixels_per_point()).ceil() as u32;
                match it.kind.as_str() {
                    "image" => match self.pictures.preview(ui.ctx(), it.id, path, px) {
                        Ok(Some((id, aspect))) => {
                            texture = Some(id);
                            e.aspect = aspect;
                            r = e.rect(&self.camera);
                        }
                        Err(msg) => status = Some(msg),
                        _ => {}
                    },
                    "model" => match self.models.preview(ui.ctx(), it.id, path, px, e.angles) {
                        Ok(id) => texture = id,
                        Err(msg) => status = Some(msg),
                    },
                    _ => {}
                }
            }
            let active = selected == Some(i);
            let note = it.kind == "note";
            p.rect_filled(
                r,
                RADIUS,
                if note {
                    Color32::from_rgb(60, 48, 42)
                } else {
                    Color32::from_rgb(35, 37, 45)
                },
            );
            let body = Rect::from_min_max(r.min + vec2(0., 32. * z), r.max);
            let (icon, _) = kind_info(&it.kind);
            if z > 0.22 {
                let header = p.with_clip_rect(r.intersect(rect));
                header.text(
                    r.min + vec2(16., 16.) * z,
                    Align2::CENTER_CENTER,
                    icon,
                    FontId::proportional(16. * z),
                    if note || active { ACCENT } else { MUTED },
                );
                header.text(
                    r.min + vec2(31., 16.) * z,
                    Align2::LEFT_CENTER,
                    &it.name,
                    FontId::proportional(13. * z),
                    PAPER,
                );
            }
            if let Some(id) = texture {
                egui::Image::new((id, body.size()))
                    .corner_radius(RADIUS)
                    .paint_at(ui, body);
            } else if note && z > 0.16 {
                let pad = 13. * z;
                // Text outside the fixed note frame is available in the editor.
                let excerpt = it.text.chars().take(2048).collect();
                let mut job = egui::text::LayoutJob::simple(
                    excerpt,
                    FontId::proportional(16. * z),
                    PAPER,
                    body.width() - 2. * pad,
                );
                job.wrap.max_rows = ((body.height() - pad) / (19. * z)).max(1.) as usize;
                let galley = p.layout_job(job);
                p.with_clip_rect(rect.intersect(body)).galley(
                    body.min + vec2(pad, 4. * z),
                    galley,
                    PAPER,
                );
            } else if !note {
                let color = if status.is_some() { ACCENT } else { MUTED };
                p.with_clip_rect(rect.intersect(body)).text(
                    body.center(),
                    Align2::CENTER_CENTER,
                    status.as_deref().unwrap_or(icon),
                    FontId::proportional(if status.is_some() { 13. } else { 30. * z }),
                    color,
                );
            }
            if self.linking
                && ui
                    .ctx()
                    .pointer_hover_pos()
                    .is_some_and(|pos| r.contains(pos))
            {
                p.rect_stroke(
                    r.expand(3.),
                    RADIUS,
                    Stroke::new(2.0_f32, ACCENT),
                    StrokeKind::Outside,
                );
            }
            if active {
                p.rect_stroke(
                    r.expand(2.),
                    RADIUS,
                    Stroke::new(1.5_f32, ACCENT),
                    StrokeKind::Outside,
                );
                p.rect_filled(
                    Rect::from_center_size(r.max, Vec2::splat(11.)),
                    RADIUS,
                    ACCENT,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_negative_coordinates_and_empty_board() {
        let mut camera = Camera::default();
        let area = Rect::from_min_size(pos2(240., 10.), vec2(640., 480.));
        camera.fit(&[], area);
        assert_eq!(camera.world(area.center()), Pos2::ZERO);
        let b = Rect::from_min_max(pos2(-9000., -600.), pos2(-1000., -100.));
        camera.focus(b, area);
        assert!(camera.screen(b.center()).distance(area.center()) < 0.01);
        assert!(area.expand(0.01).contains(camera.screen(b.min)));
        assert!(area.expand(0.01).contains(camera.screen(b.max)));
    }
    #[test]
    fn zoom_preserves_point_under_cursor_even_at_limits() {
        let mut c = Camera {
            origin: pos2(-20., 55.),
            zoom: 0.5,
        };
        let p = pos2(325., 190.);
        let w = c.world(p);
        for z in [1.5, 16., 0.0001] {
            c.zoom_at(p, z);
            assert!(c.screen(w).distance(p) < 0.001);
        }
    }
}
