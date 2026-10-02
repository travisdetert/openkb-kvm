//! The screen layout as one versioned document (ADR 0028).
//!
//! Positions are stored and sent exactly as their writer laid them out, in
//! the writer's coordinates, never translated. Every machine holding a version
//! holds the same bytes. Each machine *derives* its own view from it: itself at
//! (0, 0), and auto-placement for connected machines the document does not
//! place. Only a UI edit makes a new version.
//!
//! Replaces a per-screen last-writer-wins merge, which mixed screens from
//! different layouts and moved positions without changing their version, so
//! machines diverged and never converged.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Ordered: epoch, then timestamp, then writer id. Newer wins, whole.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
pub struct LayoutVersion {
    pub epoch: u64,
    pub timestamp: u64,
    pub writer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Layout {
    pub version: LayoutVersion,
    /// machine id → top-left, in the writer's coordinates.
    pub positions: BTreeMap<String, (i32, i32)>,
}

/// One screen of a derived view, in this machine's coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Layout {
    pub fn is_newer_than(&self, other: &Layout) -> bool {
        self.version > other.version
    }

    /// This machine's view of the screens in `present` (id → size; must include
    /// `local`): `local` at (0, 0), placed screens where the document puts them,
    /// the rest auto-placed.
    ///
    /// Auto-placement is worked out in document coordinates — to the right of
    /// everything the document places, in machine-id order — so every machine
    /// with the same document and the same connected machines places them the
    /// same way.
    pub fn view(&self, local: &str, present: &BTreeMap<String, (u32, u32)>) -> Vec<Placed> {
        let mut doc: BTreeMap<&str, (i32, i32)> = BTreeMap::new();
        for (id, &(x, y)) in &self.positions {
            if present.contains_key(id) {
                doc.insert(id.as_str(), (x, y));
            }
        }
        // Not placed by the document: queue them to the right of what is.
        let mut next_x = doc
            .iter()
            .map(|(id, &(x, _))| x + present[*id].0 as i32)
            .max()
            .unwrap_or(0);
        let top = doc.values().map(|&(_, y)| y).min().unwrap_or(0);
        for (id, &(w, _)) in present {
            if !doc.contains_key(id.as_str()) {
                doc.insert(id.as_str(), (next_x, top));
                next_x += w as i32;
            }
        }
        let (ox, oy) = doc.get(local).copied().unwrap_or((0, 0));
        doc.into_iter()
            .map(|(id, (x, y))| {
                let (width, height) = present[id];
                Placed { machine_id: id.to_string(), x: x - ox, y: y - oy, width, height }
            })
            .collect()
    }

    /// The layout a UI edit makes: `edited` positions (this machine's view
    /// coordinates) for everything on screen, plus the remembered positions of
    /// machines the document holds but that are offline now — translated into
    /// the same coordinates so they keep their place.
    pub fn edited(
        &self,
        local: &str,
        edited: &[(String, i32, i32)],
        timestamp: u64,
    ) -> Layout {
        // Where the document put this machine is where the view put (0, 0).
        let (ox, oy) = self.positions.get(local).copied().unwrap_or((0, 0));
        let mut positions: BTreeMap<String, (i32, i32)> = self
            .positions
            .iter()
            .map(|(id, &(x, y))| (id.clone(), (x - ox, y - oy)))
            .collect();
        for (id, x, y) in edited {
            positions.insert(id.clone(), (*x, *y));
        }
        // The editor's own screen always sits at (0, 0) in its own view.
        positions.entry(local.to_string()).or_insert((0, 0));
        Layout {
            version: LayoutVersion { epoch: self.version.epoch + 1, timestamp, writer: local.to_string() },
            positions,
        }
    }

    /// The first document, built from the old per-screen `saved_screens`
    /// (stored in this machine's view coordinates). Its version is the newest
    /// found there, written by this machine: the copies three machines build
    /// differ only in writer, so one machine's copy wins everywhere (ADR 0028).
    pub fn migrated(local: &str, saved: &[(String, i32, i32, u64, u64)]) -> Option<Layout> {
        if saved.is_empty() {
            return None;
        }
        let epoch = saved.iter().map(|s| s.3).max().unwrap_or(0);
        let timestamp = saved.iter().map(|s| s.4).max().unwrap_or(0);
        let mut positions: BTreeMap<String, (i32, i32)> =
            saved.iter().map(|(id, x, y, _, _)| (id.clone(), (*x, *y))).collect();
        positions.insert(local.to_string(), (0, 0));
        Some(Layout { version: LayoutVersion { epoch, timestamp, writer: local.to_string() }, positions })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn present(items: &[(&str, u32, u32)]) -> BTreeMap<String, (u32, u32)> {
        items.iter().map(|(id, w, h)| (id.to_string(), (*w, *h))).collect()
    }

    fn at(view: &[Placed], id: &str) -> (i32, i32) {
        let p = view.iter().find(|p| p.machine_id == id).unwrap();
        (p.x, p.y)
    }

    /// The desk on 2026-10-02, as studio laid it out.
    fn desk() -> Layout {
        Layout {
            version: LayoutVersion { epoch: 452, timestamp: 1, writer: "studio".into() },
            positions: [
                ("studio".to_string(), (0, 0)),
                ("mb".to_string(), (-1680, 0)),
                ("fw".to_string(), (1600, 1440)),
            ]
            .into(),
        }
    }

    fn everyone() -> BTreeMap<String, (u32, u32)> {
        present(&[("studio", 4480, 1440), ("mb", 1680, 1050), ("fw", 1440, 900)])
    }

    #[test]
    fn every_machine_derives_the_same_layout() {
        let doc = desk();
        // Relative position of fw to mb must be the same from every seat.
        for seat in ["studio", "mb", "fw"] {
            let v = doc.view(seat, &everyone());
            assert_eq!(at(&v, seat), (0, 0));
            let (mx, my) = at(&v, "mb");
            let (fx, fy) = at(&v, "fw");
            assert_eq!((fx - mx, fy - my), (1600 + 1680, 1440), "seen from {seat}");
        }
    }

    #[test]
    fn newest_version_wins_and_ties_go_to_the_highest_writer() {
        let a = desk();
        let mut b = desk();
        b.version.epoch += 1;
        assert!(b.is_newer_than(&a) && !a.is_newer_than(&b));
        let mut c = desk();
        c.version.writer = "aaa".into();
        assert!(a.is_newer_than(&c), "same epoch and time: writer id decides");
    }

    #[test]
    fn a_machine_the_document_does_not_place_is_auto_placed_the_same_everywhere() {
        let doc = desk();
        let mut with_new = everyone();
        with_new.insert("new".into(), (1920, 1080));
        let from_studio = doc.view("studio", &with_new);
        let from_fw = doc.view("fw", &with_new);
        // To the right of the rightmost placed screen (studio ends at 4480).
        assert_eq!(at(&from_studio, "new"), (4480, 0));
        let (nx, ny) = at(&from_fw, "new");
        assert_eq!((nx + 1600, ny + 1440), (4480, 0), "same place in studio's coordinates");
    }

    #[test]
    fn an_edit_keeps_offline_machines_where_they_were() {
        let doc = desk();
        // Editing on mb while fw is offline: mb's view coordinates have mb at
        // (0,0), studio at (1680,0). Move studio down 100.
        let edited = doc.edited("mb", &[("mb".into(), 0, 0), ("studio".into(), 1680, 100)], 99);
        assert_eq!(edited.version, LayoutVersion { epoch: 453, timestamp: 99, writer: "mb".into() });
        // fw kept its place relative to mb: (1600+1680, 1440).
        assert_eq!(edited.positions["fw"], (3280, 1440));
        assert_eq!(edited.positions["studio"], (1680, 100));
        // And every seat agrees again.
        let v = edited.view("fw", &everyone());
        assert_eq!(at(&v, "fw"), (0, 0));
        assert_eq!(at(&v, "mb"), (-3280, -1440));
    }

    #[test]
    fn migration_from_the_diverged_desk_converges_on_the_highest_writer() {
        // What the three machines held on 2026-10-02 (each in its own view).
        let studio = Layout::migrated(
            "b2fc6273",
            &[("b2fc6273".into(), 0, 0, 452, 488), ("8bcd02f3".into(), -1680, 0, 452, 488), ("89836dfa".into(), 1600, 1440, 452, 488)],
        )
        .unwrap();
        let mb = Layout::migrated(
            "8bcd02f3",
            &[("89836dfa".into(), 1680, 0, 452, 488), ("8bcd02f3".into(), 0, 0, 452, 488), ("b2fc6273".into(), 1680, 0, 452, 488)],
        )
        .unwrap();
        let fw = Layout::migrated(
            "89836dfa",
            &[("b2fc6273".into(), -1600, -1440, 452, 488), ("8bcd02f3".into(), -1680, 0, 452, 488), ("89836dfa".into(), 0, 0, 452, 488)],
        )
        .unwrap();
        assert!(studio.is_newer_than(&mb) && studio.is_newer_than(&fw));
        assert!(Layout::migrated("x", &[]).is_none());
    }
}
