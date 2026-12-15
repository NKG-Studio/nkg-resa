mod gpu;
mod load;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    },
    thread,
};

use eframe::egui;
use egui_wgpu::RenderState;
use wgpu::TextureView;

const MAX_TARGETS: usize = 256;
const MAX_BYTES: usize = 160 << 20;
const STOPPED: &str = "模型渲染线程已停止";

#[derive(Clone, Copy, PartialEq)]
struct View {
    width: u32,
    angles: [f32; 2],
}

impl View {
    fn height(self) -> u32 {
        self.width * 3 / 4
    }

    fn bytes(self) -> usize {
        (self.width * self.height() * 4) as usize
    }
}

struct Job {
    path: Weak<PathBuf>,
    view: View,
    reuse: Option<TextureView>,
    send: SyncSender<Result<TextureView, String>>,
    ctx: egui::Context,
}

struct Target {
    id: egui::TextureId,
    texture: TextureView,
    view: View,
}

struct Pending {
    view: View,
    receive: Receiver<Result<TextureView, String>>,
}

struct Card {
    path: Arc<PathBuf>,
    last_pass: u64,
    target: Option<Target>,
    pending: Option<Pending>,
    error: Option<String>,
}

impl Card {
    // Reserve the replacement as well as the displayed texture during resize.
    fn bytes(&self) -> usize {
        let current = self.target.as_ref().map(|t| t.view);
        let next = self.pending.as_ref().map(|p| p.view);
        current.map_or(0, View::bytes)
            + next
                .filter(|v| Some(v.width) != current.map(|c| c.width))
                .map_or(0, View::bytes)
    }

    fn poll(&mut self, rs: &RenderState) {
        let Some(pending) = &self.pending else { return };
        let view = pending.view;
        match pending.receive.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => self.error = Some(STOPPED.into()),
            Ok(Err(message)) => self.error = Some(message),
            Ok(Ok(texture)) => {
                let filter = wgpu::FilterMode::Linear;
                let id = if let Some(target) = &self.target {
                    if view.width != target.view.width {
                        rs.renderer.write().update_egui_texture_from_wgpu_texture(
                            &rs.device, &texture, filter, target.id,
                        );
                    }
                    target.id
                } else {
                    rs.renderer
                        .write()
                        .register_native_texture(&rs.device, &texture, filter)
                };
                self.target = Some(Target { id, texture, view });
            }
        }
        self.pending = None;
    }
}

pub struct Models {
    rs: RenderState,
    jobs: SyncSender<Job>,
    cards: HashMap<i64, Card>,
    bytes: usize,
}

impl Models {
    pub fn new(rs: &RenderState) -> Self {
        let (jobs, queue) = mpsc::sync_channel::<Job>(8);
        let device = rs.device.clone();
        let commands = rs.queue.clone();
        thread::spawn(move || {
            let mut gpu = gpu::Renderer::new(device, commands);
            for job in queue {
                if let Some(path) = job.path.upgrade() {
                    let result = gpu.render(&path, job.view, job.reuse);
                    let _ = job.send.send(result);
                }
                // A skipped job also opens a slot for the next visible card.
                job.ctx.request_repaint();
            }
        });
        Self {
            rs: rs.clone(),
            jobs,
            cards: HashMap::new(),
            bytes: 0,
        }
    }

    pub fn preview(
        &mut self,
        ctx: &egui::Context,
        id: i64,
        path: &Path,
        width: u32,
        angles: [f32; 2],
    ) -> Result<Option<egui::TextureId>, String> {
        let pass = ctx.cumulative_pass_nr();
        let view = View {
            width: width.clamp(4, 1536).next_multiple_of(4),
            angles,
        };
        if self
            .cards
            .get(&id)
            .is_some_and(|c| c.path.as_path() != path)
        {
            self.remove(id);
        }
        let mut displayed = None;
        let mut reuse = None;
        if let Some(card) = self.cards.get_mut(&id) {
            card.last_pass = pass;
            if card.pending.is_some() {
                self.bytes -= card.bytes();
                card.poll(&self.rs);
                self.bytes += card.bytes();
            }
            if let Some(message) = &card.error {
                return Err(message.clone());
            }
            if let Some(target) = &card.target {
                displayed = Some(target.id);
                if target.view == view || card.pending.is_some() {
                    return Ok(displayed);
                }
                if target.view.width == view.width {
                    reuse = Some(target.texture.clone());
                }
            } else if card.pending.is_some() {
                return Ok(None);
            }
        }

        let extra = if reuse.is_some() { 0 } else { view.bytes() };
        while self.bytes + extra > MAX_BYTES
            || (self.cards.len() == MAX_TARGETS && !self.cards.contains_key(&id))
        {
            // Never unregister a texture already referenced by this paint pass.
            let oldest = self
                .cards
                .iter()
                .filter(|(_, c)| c.last_pass != pass)
                .min_by_key(|(_, c)| c.last_pass);
            let Some((&old, _)) = oldest else {
                return Ok(displayed);
            };
            self.remove(old);
        }

        let path = self
            .cards
            .get(&id)
            .map_or_else(|| Arc::new(path.to_owned()), |c| c.path.clone());
        let (send, receive) = mpsc::sync_channel(1);
        let job = Job {
            path: Arc::downgrade(&path),
            view,
            reuse,
            send,
            ctx: ctx.clone(),
        };
        match self.jobs.try_send(job) {
            Ok(()) => {
                self.bytes += extra;
                let card = self.cards.entry(id).or_insert(Card {
                    path,
                    last_pass: pass,
                    target: None,
                    pending: None,
                    error: None,
                });
                card.pending = Some(Pending { view, receive });
            }
            Err(TrySendError::Full(_)) => {}
            Err(TrySendError::Disconnected(_)) => return Err(STOPPED.into()),
        }
        Ok(displayed)
    }

    pub fn remove(&mut self, id: i64) {
        if let Some(card) = self.cards.remove(&id) {
            self.bytes -= card.bytes();
            if let Some(target) = card.target {
                self.rs.renderer.write().free_texture(&target.id);
            }
        }
    }
}

impl Drop for Models {
    fn drop(&mut self) {
        let mut renderer = self.rs.renderer.write();
        for target in self.cards.values().filter_map(|card| card.target.as_ref()) {
            renderer.free_texture(&target.id);
        }
    }
}
