use super::*;

fn maximized(ctx: &Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

pub(super) fn controls(ui: &mut Ui) {
    let full = maximized(ui.ctx());
    let buttons = [
        (glyph::X, "关闭", ViewportCommand::Close),
        (
            if full {
                glyph::COPY_SIMPLE
            } else {
                glyph::SQUARE
            },
            if full { "还原" } else { "最大化" },
            ViewportCommand::Maximized(!full),
        ),
        (glyph::MINUS, "最小化", ViewportCommand::Minimized(true)),
    ];
    for (icon, name, cmd) in buttons {
        let response = ui
            .scope(|ui| {
                if icon == glyph::X {
                    ui.visuals_mut().widgets.hovered.weak_bg_fill = Color32::from_rgb(192, 57, 55);
                }
                ui.add_sized(
                    [32., 28.],
                    Button::new(RichText::new(icon).size(15.).color(PAPER)),
                )
            })
            .inner
            .on_hover_text(name);
        if response.clicked() {
            ui.ctx().send_viewport_cmd(cmd);
        }
    }
}

pub(super) fn drag_space(ui: &mut Ui) {
    let r = ui.allocate_response(ui.available_size(), Sense::click_and_drag());
    if r.double_clicked() {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized(ui.ctx())));
    } else if r.drag_started_by(PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub(super) fn board_controls(ctx: &Context, folded: bool) {
    let width = ctx.content_rect().width() - if folded { 92. } else { 292. };
    Area::new(Id::new("window buttons"))
        .movable(false)
        .anchor(Align2::RIGHT_TOP, vec2(-12., 8.))
        .fade_in(false)
        .show(ctx, |ui| {
            ui.allocate_ui_with_layout(
                vec2(width, 32.),
                Layout::right_to_left(Align::Center),
                |ui| {
                    glass()
                        .inner_margin(Margin::symmetric(4, 2))
                        .corner_radius(9)
                        .show(ui, controls);
                    drag_space(ui);
                },
            );
        });
}

pub(super) fn resize(ctx: &Context) {
    use egui::viewport::ResizeDirection::*;
    if maximized(ctx) {
        return;
    }
    let Some(p) = ctx.pointer_hover_pos() else {
        return;
    };
    let r = ctx.content_rect();
    let (dir, cursor) = match (
        p.x < r.left() + 5.,
        p.x > r.right() - 5.,
        p.y < r.top() + 5.,
        p.y > r.bottom() - 5.,
    ) {
        (true, _, true, _) => (NorthWest, CursorIcon::ResizeNwSe),
        (true, _, _, true) => (SouthWest, CursorIcon::ResizeNeSw),
        (_, true, true, _) => (NorthEast, CursorIcon::ResizeNeSw),
        (_, true, _, true) => (SouthEast, CursorIcon::ResizeNwSe),
        (true, _, _, _) => (West, CursorIcon::ResizeHorizontal),
        (_, true, _, _) => (East, CursorIcon::ResizeHorizontal),
        (_, _, true, _) => (North, CursorIcon::ResizeVertical),
        (_, _, _, true) => (South, CursorIcon::ResizeVertical),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}
