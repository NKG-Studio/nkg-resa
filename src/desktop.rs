mod board;
mod browser;
mod chrome;
mod frost;
mod panels;
mod workspace;

use crate::{
    library::{Card, Changes, Filter, Kind, Library, Meta, Node, Placement},
    model::Models,
    pictures::Pictures,
};
use board::{Camera, Drag};
use eframe::egui::{self, *};
use egui_phosphor::regular as glyph;
use panels::{glass, label, tool};
use std::{collections::HashMap, path::PathBuf, sync::mpsc, time::Duration};

const RADIUS: u8 = 5;
const SIDEBAR: f32 = 200.;
const INSPECTOR: f32 = 206.;
const ACCENT: Color32 = Color32::from_rgb(255, 151, 95);
const MUTED: Color32 = Color32::from_rgb(159, 163, 177);
const INK: Color32 = Color32::from_rgb(23, 24, 29);
const PAPER: Color32 = Color32::from_rgb(235, 237, 244);
const ORBIT: [f32; 2] = [0.55, 0.31];

fn kind_info(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "image" => (glyph::IMAGE, "图片"),
        "model" => (glyph::CUBE, "模型"),
        "note" => (glyph::NOTE, "便签"),
        _ => (glyph::FILE, "文件"),
    }
}

pub fn launch(library: Library, root: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let version = library.version()?;
    let snapshot = library.snapshot()?;
    let nodes = library.nodes()?;
    let board_id = nodes
        .iter()
        .find(|n| n.kind == Kind::Board)
        .ok_or("未找到画布")?
        .id;
    let meta = library.metadata()?;
    let cards = library.cards()?;
    snapshot.commit()?;
    let logo = image::load_from_memory(include_bytes!("../ui/logo.webp"))?.into_rgba8();
    let (width, height) = logo.dimensions();
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_decorations(false)
            .with_inner_size([1330., 850.])
            .with_min_inner_size([740., 480.])
            .with_drag_and_drop(true)
            .with_icon(IconData {
                width,
                height,
                rgba: logo.as_raw().clone(),
            }),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "NKG Resa",
        options,
        Box::new(move |cc| {
            let ctx = &cc.egui_ctx;
            configure(ctx);
            let brand = ctx.load_texture(
                "RS",
                ColorImage::from_rgba_unmultiplied([width as usize, height as usize], &logo),
                TextureOptions::LINEAR,
            );
            let rs = cc
                .wgpu_render_state
                .as_ref()
                .ok_or("未能初始化 GPU 渲染器")?;
            let models = Models::new(rs);
            let mut app = Desktop {
                root,
                library,
                browser: Default::default(),
                nodes,
                meta,
                board_id,
                version,
                last_check: 0.,
                in_library: true,
                criteria: Filter::default(),
                layout_dirty: false,
                name_dirty: false,
                text_dirty: false,
                brand,
                models,
                frost: frost::Frost::new(rs),
                pictures: Pictures::new(),
                entries: cards.into_iter().map(Entry::new).collect(),
                camera: Camera::default(),
                fit: true,
                selected: None,
                drag: None,
                pan: false,
                linking: false,
                edges: Vec::new(),
                folded: false,
                inspector: true,
                filter: "",
                query: String::new(),
                results: Vec::new(),
                focus_search: false,
                focus_note: false,
                pending: None,
                confirm: false,
                notice: None,
                imports: Vec::new(),
            };
            app.browser.sync(&app.entries, &app.nodes);
            app.refresh();
            Ok(Box::new(app))
        }),
    )?;
    Ok(())
}

fn configure(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let windows = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into()));
    for path in [
        windows.join("Fonts/msyh.ttc"),
        windows.join("Fonts/simhei.ttf"),
        PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
    ] {
        if let Ok(data) = std::fs::read(path) {
            fonts
                .font_data
                .insert("cjk".into(), FontData::from_owned(data).into());
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().push("cjk".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(ThemePreference::Dark);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(6., 6.);
        s.spacing.button_padding = vec2(9., 6.);
        s.spacing.interact_size.y = 28.;
        s.spacing.scroll = egui::style::ScrollStyle {
            floating_width: 4.,
            bar_width: 7.,
            handle_min_length: 24.,
            dormant_handle_opacity: 0.34,
            active_handle_opacity: 0.52,
            interact_handle_opacity: 0.8,
            active_background_opacity: 0.,
            interact_background_opacity: 0.,
            ..egui::style::ScrollStyle::floating()
        };
        s.visuals.selection.bg_fill = Color32::from_rgb(110, 67, 48);
        s.visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        s.visuals.extreme_bg_color = Color32::from_rgb(26, 27, 33);
        s.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        s.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        s.visuals.widgets.hovered.weak_bg_fill = Color32::from_white_alpha(20);
        s.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        s.visuals.widgets.active.bg_stroke = Stroke::NONE;
        s.visuals.window_corner_radius = RADIUS.into();
        s.visuals.menu_corner_radius = RADIUS.into();
        for w in [
            &mut s.visuals.widgets.noninteractive,
            &mut s.visuals.widgets.open,
            &mut s.visuals.widgets.inactive,
            &mut s.visuals.widgets.hovered,
            &mut s.visuals.widgets.active,
        ] {
            w.corner_radius = RADIUS.into();
        }
    });
}

struct Entry {
    card: Card,
    angles: [f32; 2],
    aspect: f32,
}
impl Entry {
    fn new(card: Card) -> Self {
        Self {
            card,
            angles: ORBIT,
            aspect: 4. / 3.,
        }
    }
}
struct Desktop {
    browser: browser::Browser,
    nodes: Vec<Node>,
    meta: HashMap<i64, Meta>,
    board_id: i64,
    in_library: bool,
    criteria: Filter,
    version: i64,
    last_check: f64,
    layout_dirty: bool,
    name_dirty: bool,
    text_dirty: bool,
    root: PathBuf,
    library: Library,
    brand: TextureHandle,
    pictures: Pictures,
    models: Models,
    frost: frost::Frost,
    entries: Vec<Entry>,
    camera: Camera,
    fit: bool,
    selected: Option<usize>,
    drag: Option<Drag>,
    pan: bool,
    linking: bool,
    edges: Vec<(usize, usize)>,
    folded: bool,
    inspector: bool,
    filter: &'static str,
    query: String,
    results: Vec<usize>,
    focus_search: bool,
    focus_note: bool,
    pending: Option<f64>,
    confirm: bool,
    notice: Option<(String, f64)>,
    imports: Vec<mpsc::Receiver<Result<(), String>>>,
}

impl Desktop {
    fn notify(&mut self, ctx: &Context, message: impl ToString) {
        self.notice = Some((message.to_string(), ctx.input(|i| i.time) + 5.));
        ctx.request_repaint_after(Duration::from_secs(5));
    }
    fn refresh(&mut self) {
        self.results.clear();
        let mut filter = if self.in_library {
            self.criteria.clone()
        } else {
            Filter::default()
        };
        filter.query = self.query.trim().into();
        filter.kind = self.filter.into();
        let matches = if filter == Filter::default() {
            None
        } else {
            match self.library.filter_ids(&filter) {
                Ok(ids) => Some(ids),
                Err(e) => {
                    self.notice = Some((e.to_string(), f64::INFINITY));
                    return;
                }
            }
        };
        if let Some(ids) = matches {
            let mut candidates = ids.into_iter().rev().peekable();
            for (i, e) in self.entries.iter().enumerate().rev() {
                let id = e.card.item.id;
                while candidates.peek().is_some_and(|&v| v > id) {
                    candidates.next();
                }
                if candidates.peek().is_none() {
                    break;
                }
                if candidates.next_if_eq(&id).is_some() {
                    self.results.push(i);
                }
            }
        } else {
            self.results.extend((0..self.entries.len()).rev());
        }
    }
    fn save(&mut self, ctx: &Context) -> bool {
        let Some(i) = self
            .selected
            .filter(|_| self.pending.is_some() || self.layout_dirty)
        else {
            return true;
        };
        if self.layout_dirty {
            let placement = self.entries[i].placement(self.board_id);
            if let Err(e) = self.library.place(&[placement]) {
                self.pending = Some(f64::INFINITY);
                self.notify(ctx, e);
                return false;
            }
            self.layout_dirty = false;
            if !self.name_dirty && !self.text_dirty {
                self.pending = None;
                return true;
            }
        }
        let item = &mut self.entries[i].card.item;
        match self.library.patch(
            item.id,
            self.name_dirty.then(|| item.name.clone()),
            self.text_dirty.then(|| item.text.clone()),
        ) {
            Ok(saved) => {
                item.name = saved.name;
                item.text = saved.text;
                self.name_dirty = false;
                self.text_dirty = false;
                self.pending = None;
                if !self.query.is_empty() {
                    self.refresh();
                }
                true
            }
            Err(err) => {
                self.pending = Some(f64::INFINITY);
                self.notify(ctx, err);
                false
            }
        }
    }
    fn select(&mut self, ctx: &Context, index: Option<usize>) -> bool {
        if index != self.selected {
            if !self.save(ctx) {
                return false;
            }
            self.selected = index;
            self.inspector = true;
            self.focus_note = false;
            ctx.memory_mut(|m| m.stop_text_input());
        }
        true
    }
    fn add_note(&mut self, ctx: &Context, center: Pos2) {
        if !self.select(ctx, None) {
            return;
        }
        match self.library.add_note("便签".into(), String::new()) {
            Ok(mut card) => {
                card.item.x = center.x as f64 - 130.;
                card.item.y = center.y as f64 - 94.;
                let id = card.item.id;
                let entry = Entry::new(card);
                let destination = self.destination();
                if let Err(err) = Self::attach(&mut self.library, &entry, destination) {
                    self.notify(ctx, format!("便签已入库，关联失败：{err}"));
                }
                self.reload(ctx);
                self.selected = self
                    .entries
                    .binary_search_by_key(&id, |e| e.card.item.id)
                    .ok();
                self.focus_note = self.selected.is_some();
                self.inspector = true;
                self.pan = false;
                self.refresh();
                ctx.request_repaint();
            }
            Err(err) => self.notify(ctx, err),
        }
    }
    fn import(&mut self, ctx: &Context, files: Vec<PathBuf>, at: Pos2) {
        if files.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.imports.push(rx);
        let root = self.root.clone();
        let destination = self.destination();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut db = match Library::open(root) {
                Ok(db) => db,
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                    ctx.request_repaint();
                    return;
                }
            };
            let cols = (files.len() as f64).sqrt().ceil() as usize;
            let rows = files.len().div_ceil(cols);
            for (i, path) in files.into_iter().enumerate() {
                let x = at.x as f64 - 160. + (i % cols) as f64 * 400. - (cols - 1) as f64 * 200.;
                let y = at.y as f64 - 120. + (i / cols) as f64 * 450. - (rows - 1) as f64 * 225.;
                let result = db
                    .import_path(&path)
                    .and_then(|mut card| {
                        card.item.x = x;
                        card.item.y = y;
                        Self::attach(&mut db, &Entry::new(card), destination)
                    })
                    .map_err(|err| format!("{}：{err}", path.display()));
                if tx.send(result).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
            drop(tx);
            ctx.request_repaint();
        });
    }
    fn poll_imports(&mut self, ctx: &Context) {
        let mut error = None;
        let before = self.imports.len();
        self.imports.retain(|rx| {
            loop {
                match rx.try_recv() {
                    Ok(Ok(())) => (),
                    Ok(Err(e)) => error = Some(e),
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => return false,
                }
            }
        });
        if before != self.imports.len() {
            self.last_check = f64::NEG_INFINITY;
        }
        if let Some(e) = error {
            self.notify(ctx, e);
        }
    }
    fn shortcuts(&mut self, ctx: &Context) {
        if matches!(self.drag, Some(Drag::Link(_))) && ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.drag = None;
            self.linking = false;
            return;
        }
        if self.confirm || self.drag.is_some() || self.browser.modal_open() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::K)) {
            self.folded = false;
            self.focus_search = true;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Num0)) {
            self.fit = true;
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Delete)) && self.selected.is_some() {
            self.confirm = true;
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.select(ctx, None);
            self.pan = false;
            self.linking = false;
        }
        if ctx.input(|i| i.modifiers.is_none() && i.key_pressed(Key::N)) {
            self.add_note(ctx, self.camera.world(self.workspace(ctx).center()));
        }
        if !self.in_library
            && let Some(key) = ctx.input(|i| {
                [Key::H, Key::V, Key::L]
                    .into_iter()
                    .find(|&k| i.modifiers.is_none() && i.key_pressed(k))
            })
        {
            self.pan = key == Key::H;
            self.linking = key == Key::L;
        }
    }
    fn workspace(&self, ctx: &Context) -> Rect {
        let mut r = ctx.content_rect().shrink(28.);
        r.min.y += 36.;
        if !self.folded {
            r.min.x += SIDEBAR + 24.;
        }
        if self.selected.is_some() && self.inspector && r.width() > 560. {
            r.max.x -= INSPECTOR + 24.;
        }
        r.max.y -= 40.;
        r
    }
}
impl eframe::App for Desktop {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll_imports(ctx);
        self.sync(ctx);
        self.shortcuts(ctx);
        if self.fit && !self.in_library {
            self.camera.fit(&self.entries, self.workspace(ctx));
            self.fit = false;
        }
        if !self.confirm && !self.browser.modal_open() {
            let dropped = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .collect::<Vec<_>>()
            });
            if !dropped.is_empty() {
                let pos = ctx
                    .pointer_hover_pos()
                    .unwrap_or_else(|| self.workspace(ctx).center());
                self.import(ctx, dropped, self.camera.world(pos));
            }
        }
        frost::background(ctx);
        if self.in_library {
            self.browser(ctx);
        } else {
            CentralPanel::default()
                .frame(Frame::NONE)
                .show(ctx, |ui| self.board(ui));
        }
        self.panels(ctx);
        self.frost.composite(ctx);
        chrome::resize(ctx);
        if self
            .pending
            .is_some_and(|deadline| ctx.input(|i| i.time) >= deadline)
        {
            self.save(ctx);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && (!self.save(ctx) || !self.imports.is_empty())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if !self.imports.is_empty() {
                self.notify(ctx, "请等素材导入完成再关闭窗口");
            }
        }
    }
}
