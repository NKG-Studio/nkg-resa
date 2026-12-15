use super::*;
use crate::library::{Error, Result};
use std::collections::HashSet;

#[derive(Clone, Copy)]
pub(super) enum Destination {
    Library(Option<i64>),
    Board(i64),
}

impl Entry {
    pub(super) fn placement(&self, board: i64) -> Placement {
        let it = &self.card.item;
        Placement {
            board,
            item: it.id,
            x: it.x,
            y: it.y,
            width: it.width,
            angles: self.angles,
        }
    }
}

impl Desktop {
    pub(super) fn destination(&self) -> Destination {
        if self.in_library {
            Destination::Library(self.criteria.folder)
        } else {
            Destination::Board(self.board_id)
        }
    }
    pub(super) fn attach(db: &mut Library, entry: &Entry, destination: Destination) -> Result<()> {
        match destination {
            Destination::Library(None) => Ok(()),
            Destination::Library(Some(folder)) => db.organize(
                &[entry.card.item.id],
                &Changes {
                    add: vec![folder],
                    ..Default::default()
                },
            ),
            Destination::Board(board) => db.place(&[entry.placement(board)]),
        }
    }
    pub(super) fn sync(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        ctx.request_repaint_after(Duration::from_secs(1));
        if now - self.last_check < 1.
            || self.drag.is_some()
            || self.pending.is_some()
            || self.confirm
            || self.browser.modal_open()
        {
            return;
        }
        self.last_check = now;
        match self.library.version() {
            Ok(version) if version != self.version => self.reload(ctx),
            Err(e) => self.notify(ctx, e),
            _ => {}
        }
    }
    pub(super) fn reload(&mut self, ctx: &Context) {
        if !self.save(ctx) {
            return;
        }
        if let Err(e) = self.load((!self.in_library).then_some(self.board_id), false) {
            self.notify(ctx, e);
        }
        ctx.request_repaint();
    }
    pub(super) fn switch(&mut self, ctx: &Context, board: Option<i64>) {
        if !self.save(ctx) {
            return;
        }
        if let Err(e) = self.load(board, true) {
            self.notify(ctx, e);
        }
        ctx.memory_mut(|m| m.stop_text_input());
        ctx.request_repaint();
    }
    fn load(&mut self, board: Option<i64>, switching: bool) -> Result<()> {
        let version = self.library.version()?;
        let snapshot = self.library.snapshot()?;
        let nodes = self.library.nodes()?;
        let meta = self.library.metadata()?;
        let has = |id, kind| nodes.iter().any(|n| n.id == id && n.kind == kind);
        let active = board.filter(|&id| has(id, Kind::Board));
        let entries: Vec<_> = if let Some(id) = active {
            self.library
                .board_cards(id)?
                .into_iter()
                .map(|(card, angles)| Entry {
                    angles,
                    ..Entry::new(card)
                })
                .collect()
        } else {
            self.library.cards()?.into_iter().map(Entry::new).collect()
        };
        let mut edges = Vec::new();
        if let Some(id) = active {
            let index = |item| {
                entries
                    .binary_search_by_key(&item, |e| e.card.item.id)
                    .map_err(|_| Error::NotFound)
            };
            for edge in self.library.edges(id)? {
                edges.push((index(edge.source)?, index(edge.target)?));
            }
        }
        snapshot.commit()?;
        let previous = self.selected.map(|i| self.entries[i].card.item.id);
        if switching || self.in_library != active.is_none() {
            self.fit = true;
            self.pan = false;
            self.linking = false;
            self.query.clear();
            self.criteria = Filter::default();
            self.browser.clear_view();
            self.filter = "";
            self.focus_note = false;
            self.selected = None;
        } else {
            self.selected =
                previous.and_then(|id| entries.binary_search_by_key(&id, |e| e.card.item.id).ok());
        }
        if let Some(id) = active {
            self.board_id = id;
        } else if !has(self.board_id, Kind::Board) {
            self.board_id = nodes
                .iter()
                .find(|n| n.kind == Kind::Board)
                .ok_or(Error::NotFound)?
                .id;
        }
        self.criteria.folder = self.criteria.folder.filter(|&id| has(id, Kind::Folder));
        self.criteria.board = self.criteria.board.filter(|&id| has(id, Kind::Board));
        self.criteria.tags.retain(|&id| has(id, Kind::Tag));
        for &id in self.meta.keys() {
            if !meta.contains_key(&id) {
                self.models.remove(id);
                self.pictures.remove(id);
            }
        }
        self.in_library = active.is_none();
        self.version = version;
        self.nodes = nodes;
        self.meta = meta;
        self.entries = entries;
        self.edges = edges;
        if self.in_library {
            self.browser.sync(&self.entries, &self.nodes);
        }
        self.refresh();
        Ok(())
    }
    pub(super) fn add_to_board(&mut self, ctx: &Context, items: &[i64], board: i64) {
        if !self.save(ctx) {
            return;
        }
        let result = (|| -> Result<()> {
            let current = self.library.placements(Some(board))?;
            let mut included: HashSet<_> = current.iter().map(|p| p.item).collect();
            let start = current
                .iter()
                .map(|p| p.x + p.width + 40.)
                .fold(0., f64::max);
            let cols = (items.len() as f64).sqrt().ceil() as usize;
            let mut added = Vec::new();
            for &item in items {
                if !included.insert(item) {
                    continue;
                }
                let i = self
                    .entries
                    .binary_search_by_key(&item, |e| e.card.item.id)
                    .map_err(|_| Error::NotFound)?;
                let mut p = self.entries[i].placement(board);
                p.x = start + (added.len() % cols) as f64 * 400.;
                p.y = (added.len() / cols) as f64 * 450.;
                added.push(p);
            }
            if !added.is_empty() {
                self.library.place(&added)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => self.switch(ctx, Some(board)),
            Err(e) => self.notify(ctx, e),
        }
    }
}
