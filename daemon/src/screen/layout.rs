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
        // A screen the document places away from the rest of the desk is
        // treated as unplaced, so it is auto-placed beside it like a new one.
        let attached = attached_group(&self.version.writer, &doc, present);
        doc.retain(|id, _| attached.contains(id));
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
        // A machine id is never empty; an old migration carried one along.
        positions.remove("");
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

/// How far apart two screens can sit across a side and still count as
/// touching: the gap edge crossing slides over (`SLIDE_GAP_PX` in edge.rs).
const ATTACH_GAP_PX: i32 = 64;

/// Whether two screens touch: they overlap, or face each other across a side
/// with at most `ATTACH_GAP_PX` between them and some of that side shared.
fn touches(a: (i32, i32, u32, u32), b: (i32, i32, u32, u32)) -> bool {
    let (ax0, ay0, ax1, ay1) = (a.0, a.1, a.0 + a.2 as i32, a.1 + a.3 as i32);
    let (bx0, by0, bx1, by1) = (b.0, b.1, b.0 + b.2 as i32, b.1 + b.3 as i32);
    let shared_y = ay1.min(by1) - ay0.max(by0);
    let shared_x = ax1.min(bx1) - ax0.max(bx0);
    let gap_x = (bx0 - ax1).max(ax0 - bx1); // negative when the x ranges overlap
    let gap_y = (by0 - ay1).max(ay0 - by1);
    (shared_y > 0 && gap_x <= ATTACH_GAP_PX) || (shared_x > 0 && gap_y <= ATTACH_GAP_PX)
}

/// The placed screens joined to the desk: everything reachable, side by side,
/// from the document's writer (or, when it is not here, the lowest machine
/// id). Every machine with the same document and screens gets the same group,
/// whichever machine it is.
fn attached_group<'a>(
    writer: &str,
    doc: &BTreeMap<&'a str, (i32, i32)>,
    present: &BTreeMap<String, (u32, u32)>,
) -> std::collections::BTreeSet<&'a str> {
    let mut group = std::collections::BTreeSet::new();
    let anchor = doc.keys().copied().find(|id| *id == writer).or_else(|| doc.keys().next().copied());
    let Some(anchor) = anchor else { return group };
    let rect = |id: &str| {
        let (x, y) = doc[id];
        let (w, h) = present[id];
        (x, y, w, h)
    };
    let mut queue = vec![anchor];
    group.insert(anchor);
    while let Some(id) = queue.pop() {
        for other in doc.keys().copied() {
            if !group.contains(other) && touches(rect(id), rect(other)) {
                group.insert(other);
                queue.push(other);
            }
        }
    }
    group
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

    /// A three-machine desk (2026-10-02), as the desktop laid it out.
    fn desk() -> Layout {
        Layout {
            version: LayoutVersion { epoch: 452, timestamp: 1, writer: "desktop".into() },
            positions: [
                ("desktop".to_string(), (0, 0)),
                ("laptop".to_string(), (-1680, 0)),
                ("linux".to_string(), (1600, 1440)),
            ]
            .into(),
        }
    }

    fn everyone() -> BTreeMap<String, (u32, u32)> {
        present(&[("desktop", 4480, 1440), ("laptop", 1680, 1050), ("linux", 1440, 900)])
    }

    #[test]
    fn every_machine_derives_the_same_layout() {
        let doc = desk();
        // Relative position of linux to laptop must be the same from every seat.
        for seat in ["desktop", "laptop", "linux"] {
            let v = doc.view(seat, &everyone());
            assert_eq!(at(&v, seat), (0, 0));
            let (mx, my) = at(&v, "laptop");
            let (fx, fy) = at(&v, "linux");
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
        let from_desktop = doc.view("desktop", &with_new);
        let from_linux = doc.view("linux", &with_new);
        // To the right of the rightmost placed screen (the desktop ends at 4480).
        assert_eq!(at(&from_desktop, "new"), (4480, 0));
        let (nx, ny) = at(&from_linux, "new");
        assert_eq!((nx + 1600, ny + 1440), (4480, 0), "same place in the desktop's coordinates");
    }

    /// The desk on 2026-11-24: the document (migrated from February's data)
    /// put the imac 85,000 px to the right of everything, so the window's
    /// canvas, centred on all screens, showed none of them.
    #[test]
    fn a_screen_placed_away_from_the_desk_is_auto_placed_beside_it() {
        let mut doc = desk();
        doc.positions.insert("imac".into(), (87624, 877));
        let mut here = everyone();
        here.insert("imac".into(), (2560, 1440));
        for seat in ["desktop", "linux", "imac"] {
            let v = doc.view(seat, &here);
            let (dx, dy) = at(&v, "desktop");
            let (ix, iy) = at(&v, "imac");
            // Right of the rightmost attached screen (the desktop ends at 4480).
            assert_eq!((ix - dx, iy - dy), (4480, 0), "seen from {seat}");
        }
        // Screens that touch stay exactly where the document put them.
        let v = doc.view("desktop", &here);
        assert_eq!(at(&v, "laptop"), (-1680, 0));
        assert_eq!(at(&v, "linux"), (1600, 1440));
    }

    #[test]
    fn a_small_gap_still_counts_as_touching() {
        assert!(touches((0, 0, 100, 100), (140, 50, 100, 100)), "40 px gap, sides shared");
        assert!(touches((0, 0, 100, 100), (50, 50, 100, 100)), "overlap");
        assert!(!touches((0, 0, 100, 100), (100, 100, 100, 100)), "corner only");
        assert!(!touches((0, 0, 100, 100), (300, 0, 100, 100)), "200 px away");
    }

    #[test]
    fn an_edit_drops_an_empty_machine_id() {
        let mut doc = desk();
        doc.positions.insert(String::new(), (1920, 0));
        let edited = doc.edited("desktop", &[("desktop".into(), 0, 0)], 5);
        assert!(!edited.positions.contains_key(""));
    }

    #[test]
    fn an_edit_keeps_offline_machines_where_they_were() {
        let doc = desk();
        // Editing on the laptop while linux is offline: the laptop's view has it at
        // (0,0), the desktop at (1680,0). Move the desktop down 100.
        let edited = doc.edited("laptop", &[("laptop".into(), 0, 0), ("desktop".into(), 1680, 100)], 99);
        assert_eq!(edited.version, LayoutVersion { epoch: 453, timestamp: 99, writer: "laptop".into() });
        // linux kept its place relative to the laptop: (1600+1680, 1440).
        assert_eq!(edited.positions["linux"], (3280, 1440));
        assert_eq!(edited.positions["desktop"], (1680, 100));
        // And every seat agrees again.
        let v = edited.view("linux", &everyone());
        assert_eq!(at(&v, "linux"), (0, 0));
        assert_eq!(at(&v, "laptop"), (-3280, -1440));
    }

    #[test]
    fn migration_from_the_diverged_desk_converges_on_the_highest_writer() {
        // What the three machines held on 2026-10-02 (each in its own view).
        let desktop = Layout::migrated(
            "b2fc6273",
            &[("b2fc6273".into(), 0, 0, 452, 488), ("8bcd02f3".into(), -1680, 0, 452, 488), ("89836dfa".into(), 1600, 1440, 452, 488)],
        )
        .unwrap();
        let laptop = Layout::migrated(
            "8bcd02f3",
            &[("89836dfa".into(), 1680, 0, 452, 488), ("8bcd02f3".into(), 0, 0, 452, 488), ("b2fc6273".into(), 1680, 0, 452, 488)],
        )
        .unwrap();
        let linux = Layout::migrated(
            "89836dfa",
            &[("b2fc6273".into(), -1600, -1440, 452, 488), ("8bcd02f3".into(), -1680, 0, 452, 488), ("89836dfa".into(), 0, 0, 452, 488)],
        )
        .unwrap();
        assert!(desktop.is_newer_than(&laptop) && desktop.is_newer_than(&linux));
        assert!(Layout::migrated("x", &[]).is_none());
    }
}
