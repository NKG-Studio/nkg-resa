use super::*;

pub(super) fn glass() -> Frame {
    Frame::new()
        .inner_margin(7)
        .corner_radius(RADIUS)
        .fill(frost::TINT)
        .stroke(Stroke::new(1.0_f32, frost::RIM))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 22,
            spread: 0,
            color: Color32::from_black_alpha(46),
        })
}
fn float(name: &str, anchor: Align2, offset: Vec2) -> Area {
    Area::new(Id::new(name))
        .anchor(anchor, offset)
        .movable(false)
        .fade_in(false)
        .order(Order::Middle)
}
fn strip(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    glass().inner_margin(4).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        ui.spacing_mut().button_padding = vec2(5., 3.);
        ui.horizontal(contents);
    });
}
pub(super) fn tool(ui: &mut Ui, icon: &str, hint: &str, active: bool) -> bool {
    let b = Button::new(
        RichText::new(icon)
            .size(17.)
            .color(if active { INK } else { PAPER }),
    )
    .fill(if active { ACCENT } else { Color32::TRANSPARENT })
    .stroke(Stroke::NONE);
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::splat(3.);
        ui.add_sized([28., 28.], b)
    })
    .inner
    .on_hover_text(hint)
    .clicked()
}
pub(super) fn label(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).color(MUTED).size(12.));
}

impl Desktop {
    fn sidebar(&mut self, ctx: &Context) {
        float("library", Align2::LEFT_TOP, vec2(12., 12.)).show(ctx, |ui| {
            glass().show(ui, |ui| {
                if self.folded {
                    if tool(ui, glyph::SIDEBAR_SIMPLE, "展开素材库", false) {
                        self.folded = false;
                    }
                    return;
                }
                ui.set_width(SIDEBAR);
                ui.spacing_mut().item_spacing.y = 4.;
                ui.horizontal(|ui| {
                    ui.add(egui::Image::new((self.brand.id(), Vec2::splat(26.))));
                    let name = self
                        .nodes
                        .iter()
                        .find(|n| n.id == self.board_id)
                        .map_or("画布", |n| n.name.as_str());
                    ui.add_sized(
                        [SIDEBAR - 70., 28.],
                        Label::new(RichText::new(name).strong().size(16.).color(PAPER)).truncate(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, glyph::SIDEBAR_SIMPLE, "收起素材库", false) {
                            self.folded = true;
                        }
                    });
                });
                Frame::new()
                    .fill(Color32::from_black_alpha(66))
                    .inner_margin(Margin::symmetric(6, 1))
                    .corner_radius(RADIUS)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(glyph::MAGNIFYING_GLASS)
                                    .size(16.)
                                    .color(MUTED),
                            );
                            let search = ui.add(
                                TextEdit::singleline(&mut self.query)
                                    .frame(false)
                                    .desired_width(SIDEBAR - 82.)
                                    .hint_text("搜索素材"),
                            );
                            if self.focus_search {
                                search.request_focus();
                                self.focus_search = false;
                            }
                            let mut changed = search.changed();
                            if self.query.is_empty() {
                                label(
                                    ui,
                                    if cfg!(target_os = "macos") {
                                        "⌘K"
                                    } else {
                                        "Ctrl K"
                                    },
                                );
                            } else if ui.small_button(glyph::X).clicked() {
                                self.query.clear();
                                changed = true;
                            }
                            if changed {
                                self.refresh();
                            }
                        });
                    });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    ui.spacing_mut().button_padding.x = 4.;
                    for k in ["", "image", "model", "note", "file"] {
                        let name = if k.is_empty() {
                            "全部"
                        } else {
                            kind_info(k).1
                        };
                        let chosen = self.filter == k;
                        if ui
                            .add(
                                Button::new(RichText::new(name).size(13.).color(if chosen {
                                    ACCENT
                                } else {
                                    MUTED
                                }))
                                .selected(chosen),
                            )
                            .clicked()
                        {
                            self.filter = k;
                            self.refresh();
                        }
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    label(ui, "素材库");
                    label(ui, &self.results.len().to_string());
                    if !self.imports.is_empty() {
                        ui.spinner();
                    }
                });
                if self.results.is_empty() && !self.entries.is_empty() {
                    label(ui, "未找到素材");
                }
                let mut goto = None;
                let list_height = (ctx.content_rect().height() - 264.).max(90.);
                ui.scope(|ui| {
                    ui.set_max_height(list_height);
                    ui.spacing_mut().item_spacing.y = 2.;
                    ScrollArea::vertical()
                        .max_height(list_height)
                        .auto_shrink([false, true])
                        .show_rows(ui, 30., self.results.len(), |ui, range| {
                            for index in range {
                                let i = self.results[index];
                                let it = &self.entries[i].card.item;
                                let (rect, response) = ui.allocate_exact_size(
                                    vec2(ui.available_width(), 30.),
                                    Sense::click(),
                                );
                                let selected = self.selected == Some(i);
                                let painter = ui.painter();
                                if selected || response.hovered() {
                                    painter.rect_filled(
                                        rect,
                                        RADIUS,
                                        if selected {
                                            Color32::from_rgb(79, 59, 50)
                                        } else {
                                            Color32::from_white_alpha(14)
                                        },
                                    );
                                }
                                painter.text(
                                    rect.left_center() + vec2(18., 0.),
                                    Align2::CENTER_CENTER,
                                    kind_info(&it.kind).0,
                                    FontId::proportional(18.),
                                    if selected { ACCENT } else { MUTED },
                                );
                                let title = if it.kind == "note"
                                    && it.name == "便签"
                                    && !it.text.trim().is_empty()
                                {
                                    it.text.trim().lines().next().unwrap_or(&it.name)
                                } else {
                                    &it.name
                                };
                                let mut job = egui::text::LayoutJob::simple(
                                    title.chars().take(160).collect(),
                                    FontId::proportional(14.),
                                    PAPER,
                                    rect.width() - 46.,
                                );
                                job.wrap.max_rows = 1;
                                job.wrap.break_anywhere = true;
                                let g = painter.layout_job(job);
                                painter.galley(
                                    rect.left_center() + vec2(36., -g.size().y / 2.),
                                    g,
                                    PAPER,
                                );
                                if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    goto = Some(i);
                                }
                            }
                        });
                });
                if let Some(i) = goto
                    && self.select(ctx, Some(i))
                {
                    self.camera
                        .focus(self.entries[i].bounds(), self.workspace(ctx));
                    ctx.request_repaint();
                }
            });
        });
    }
    fn inspector(&mut self, ctx: &Context, i: usize) {
        let top = if self.in_library { 58. } else { 48. };
        float("inspector", Align2::RIGHT_TOP, vec2(-12., top)).show(ctx, |ui| {
            glass().show(ui, |ui| {
                if !self.inspector {
                    if tool(ui, glyph::SLIDERS_HORIZONTAL, "展开属性", false) {
                        self.inspector = true;
                    }
                    return;
                }
                ui.set_width(INSPECTOR);
                let mut download = false;
                let card = &mut self.entries[i].card;
                let it = &mut card.item;
                let (icon, name) = kind_info(&it.kind);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon).color(ACCENT).size(19.));
                    ui.strong(name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tool(ui, glyph::X, "收起属性", false) {
                            self.inspector = false;
                        }
                        if tool(
                            ui,
                            glyph::TRASH,
                            if self.in_library {
                                "删除素材"
                            } else {
                                "从画布移除"
                            },
                            false,
                        ) {
                            self.confirm = true;
                        }
                        if card.path.is_some() {
                            download = tool(ui, glyph::DOWNLOAD_SIMPLE, "另存原文件", false);
                        }
                    });
                });
                label(ui, "名称");
                let title = ui.add(
                    TextEdit::singleline(&mut it.name)
                        .id_salt((it.id, "name"))
                        .desired_width(INSPECTOR - 18.)
                        .margin(8),
                );
                label(
                    ui,
                    if it.kind == "note" {
                        "正文"
                    } else {
                        "备注"
                    },
                );
                let text = ScrollArea::vertical()
                    .id_salt((it.id, "body"))
                    .max_height((ctx.content_rect().height() - 290.).clamp(100., 360.))
                    .show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(&mut it.text)
                                .id_salt((it.id, "text"))
                                .hint_text("添加内容或关键词")
                                .desired_width(INSPECTOR - 18.)
                                .desired_rows(6)
                                .margin(8),
                        )
                    })
                    .inner;
                if let Some(meta) = self.meta.get(&it.id)
                    && !meta.links.is_empty()
                {
                    ScrollArea::vertical()
                        .id_salt("relations")
                        .max_height(68.)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for node in &self.nodes {
                                    if meta.links.contains(&node.id) {
                                        let color = node
                                            .color
                                            .as_ref()
                                            .and_then(|c| Color32::from_hex(c).ok())
                                            .unwrap_or(MUTED);
                                        ui.colored_label(color, &node.name);
                                    }
                                }
                            });
                        });
                }
                if self.focus_note {
                    text.request_focus();
                    self.focus_note = false;
                }
                if title.changed() || text.changed() {
                    self.name_dirty |= title.changed();
                    self.text_dirty |= text.changed();
                    self.pending = Some(ctx.input(|i| i.time) + 0.3);
                    ctx.request_repaint_after(Duration::from_millis(310));
                }
                if download
                    && let Some(path) = &card.path
                    && let Some(to) = rfd::FileDialog::new().set_file_name(&it.name).save_file()
                    && let Err(e) = std::fs::copy(path, to)
                {
                    self.notify(ctx, e);
                }
                if self.pending == Some(f64::INFINITY) && self.drag.is_none() {
                    ui.horizontal(|ui| {
                        if ui.button("重试保存").clicked() {
                            self.save(ctx);
                        }
                        if ui.button("放弃修改").clicked() {
                            self.pending = None;
                            self.layout_dirty = false;
                            self.name_dirty = false;
                            self.text_dirty = false;
                            self.notice = None;
                            self.reload(ctx);
                        }
                    });
                }
            });
        });
    }
    fn deletion(&mut self, ctx: &Context, i: usize) {
        let it = &self.entries[i].card.item;
        let modal = Modal::new(Id::new("delete"))
            .frame(glass().inner_margin(16))
            .show(ctx, |ui| {
                ui.set_width(300.);
                ui.heading(if self.in_library {
                    "删除素材？"
                } else {
                    "从当前画布移除？"
                });
                ui.label(&it.name);
                ui.label(if self.in_library {
                    "将从素材库和全部画布中删除，无法撤销。"
                } else {
                    "素材库和其他画布不受影响。"
                });
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close();
                    }
                    ui.add(
                        Button::new(
                            RichText::new(if self.in_library { "删除" } else { "移除" })
                                .color(Color32::WHITE),
                        )
                        .fill(Color32::from_rgb(182, 62, 54)),
                    )
                    .clicked()
                })
                .inner
            });
        if modal.inner {
            self.confirm = false;
            let id = it.id;
            if !self.in_library && !self.save(ctx) {
                return;
            }
            let result = if self.in_library {
                self.library.delete(id)
            } else {
                self.library.unplace(self.board_id, &[id])
            };
            match result {
                Ok(()) => {
                    self.selected = None;
                    self.pending = None;
                    self.layout_dirty = false;
                    self.name_dirty = false;
                    self.text_dirty = false;
                    self.reload(ctx);
                }
                Err(e) => self.notify(ctx, e),
            }
        } else if modal.should_close() {
            self.confirm = false;
        }
    }
    fn toolbar(&mut self, ctx: &Context) {
        float("tools", Align2::CENTER_BOTTOM, vec2(0., -12.)).show(ctx, |ui| {
            strip(ui, |ui| {
                if ui.button("素材库").clicked() {
                    self.switch(ctx, None);
                    return;
                }
                ui.separator();
                if tool(ui, glyph::CURSOR, "选择  V", !self.pan && !self.linking) {
                    self.pan = false;
                    self.linking = false;
                }
                if tool(ui, glyph::HAND_PALM, "平移  H / 空格", self.pan) {
                    self.pan = true;
                    self.linking = false;
                }
                if tool(
                    ui,
                    glyph::ARROW_UP_RIGHT,
                    "连线  L · 从一张卡片拖到另一张，右键断开",
                    self.linking,
                ) {
                    self.linking = !self.linking;
                    self.pan = false;
                }
                ui.separator();
                if tool(ui, glyph::NOTE_PENCIL, "新建便签  N", false) {
                    self.add_note(ctx, self.camera.world(self.workspace(ctx).center()));
                }
                if tool(ui, glyph::PLUS, "导入素材", false)
                    && let Some(files) = rfd::FileDialog::new().pick_files()
                {
                    self.import(ctx, files, self.camera.world(self.workspace(ctx).center()));
                }
            });
        });
        float("zoom", Align2::RIGHT_BOTTOM, vec2(-12., -12.)).show(ctx, |ui| {
            strip(ui, |ui| {
                let center = self.workspace(ctx).center();
                let z = self.camera.zoom;
                if tool(ui, glyph::MINUS, "缩小", false) {
                    self.camera.zoom_at(center, z / 1.25);
                }
                let percent = if z < 0.1 {
                    format!("{:.1}%", z * 100.)
                } else {
                    format!("{:.0}%", z * 100.)
                };
                if ui
                    .add_sized([46., 28.], Button::new(percent))
                    .on_hover_text("原始大小")
                    .clicked()
                {
                    self.camera.zoom_at(center, 1.);
                }
                if tool(ui, glyph::PLUS, "放大", false) {
                    self.camera.zoom_at(center, z * 1.25);
                }
                ui.separator();
                if tool(ui, glyph::CORNERS_OUT, "适应全部  Ctrl+0", false) {
                    self.fit = true;
                    ctx.request_repaint();
                }
            });
        });
    }
    pub(super) fn panels(&mut self, ctx: &Context) {
        if !self.in_library {
            chrome::board_controls(ctx, self.folded);
            self.sidebar(ctx);
            self.toolbar(ctx);
        }
        if let Some(i) = self.selected {
            self.inspector(ctx, i);
            if self.confirm
                && let Some(current) = self.selected
            {
                self.deletion(ctx, current);
            }
        }
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let p = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("drop")));
            p.rect_filled(ctx.content_rect(), 0, Color32::from_black_alpha(154));
            p.text(
                ctx.content_rect().center(),
                Align2::CENTER_CENTER,
                "松开以导入素材",
                FontId::proportional(22.),
                PAPER,
            );
        }
        if let Some((msg, until)) = &self.notice
            && ctx.input(|i| i.time) < *until
        {
            float("notice", Align2::CENTER_BOTTOM, vec2(0., -86.)).show(ctx, |ui| {
                glass().show(ui, |ui| {
                    ui.set_max_width(420.);
                    ui.colored_label(ACCENT, msg);
                });
            });
        }
    }
}
