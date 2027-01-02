//! Any number of changed files in one list, of which only what is on screen
//! is made. Heights are known before anything is drawn, so the list can go
//! to any line at once and stays in place when files above it grow.
//!
//! The idea is that of Pierre's CodeView; see `crates/diffs`.
use crate::{
    diff_panel_view::{FILE_HEADER_HEIGHT, FileFind, FileRows, Lane, Look},
    empty_workspace::{muted_color, page_color},
    review_file::ReviewFile,
};
use butler_diffs::{Pages, Side};
use incular::{
    prelude::*,
    widgets::{ClipRect, ExcludeFocus},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ops::Range,
    rc::{Rc, Weak},
};

const HEADER: f64 = FILE_HEADER_HEIGHT as f64;
const NOTE: f64 = 32.0;

pub type MakeGap = Rc<dyn Fn(usize, Option<u32>) -> Widget>;

/// What is under a file's name.
pub enum Body {
    Closed,
    Note(String),
    /// On its way, and how many lines it will have at a guess.
    Waiting(u32),
    Rows {
        notes: Vec<String>,
        file: Rc<ReviewFile>,
        find: Rc<FileFind>,
        gap: MakeGap,
    },
}

pub struct ListFile {
    pub path: Rc<[u8]>,
    name: String,
    pub header: Rc<dyn Fn() -> Widget>,
    pub body: Body,
}

impl ListFile {
    pub fn new(path: &[u8], header: Rc<dyn Fn() -> Widget>, body: Body) -> Self {
        Self {
            path: path.into(),
            name: String::from_utf8_lossy(path).into_owned(),
            header,
            body,
        }
    }
}

enum LaidBody {
    Closed,
    One(f64),
    Rows(FileRows, Rc<Pages>, usize),
}

/// Where everything is, for one width.
struct Laid {
    files: Rc<[ListFile]>,
    bodies: Vec<LaidBody>,
    /// The top of each file, and of the end.
    tops: Vec<f64>,
    /// The first item of each file, and one past the last.
    firsts: Vec<usize>,
}

/// One item of the list.
enum Item {
    Header,
    Note(usize),
    Page(usize),
}

impl Laid {
    fn find(&self, item: usize) -> (usize, Item) {
        let file = self.firsts.partition_point(|first| *first <= item) - 1;
        let inside = item - self.firsts[file];
        let item = match (&self.bodies[file], inside) {
            (_, 0) => Item::Header,
            (LaidBody::Rows(_, _, notes), _) if inside > *notes => Item::Page(inside - 1 - notes),
            _ => Item::Note(inside - 1),
        };
        (file, item)
    }

    fn extent(&self, item: usize) -> f64 {
        match self.find(item) {
            (_, Item::Header) => HEADER,
            (file, Item::Page(page)) => match &self.bodies[file] {
                LaidBody::Rows(_, pages, _) => {
                    pages.page(page).map_or(0.0, |page| f64::from(page.height))
                }
                _ => 0.0,
            },
            (file, Item::Note(_)) => match &self.bodies[file] {
                LaidBody::One(height) => *height,
                _ => NOTE,
            },
        }
    }

    fn end(&self) -> f64 {
        self.tops.last().copied().unwrap_or(0.0)
    }

    fn file_at(&self, top: f64) -> Option<usize> {
        let after = self.tops.partition_point(|first| *first <= top);
        let last = self.files.len().checked_sub(1)?;
        Some(after.saturating_sub(1).min(last))
    }

    fn place_of(&self, path: &[u8]) -> Option<usize> {
        self.files.iter().position(|file| *file.path == *path)
    }

    /// The top of a line, if its file is open and read.
    fn line_top(&self, file: usize, side: Side, number: u32) -> Option<f64> {
        let LaidBody::Rows(rows, _, notes) = &self.bodies[file] else {
            return None;
        };
        let row = rows.rows.row_of(side, number)?;
        let above = HEADER + *notes as f64 * NOTE;
        Some(self.tops[file] + above + f64::from(rows.row_top(row)))
    }
}

/// What was at the top of the pane.
enum Anchor {
    /// So far below a file's top.
    File(usize, f64),
    Line(usize, Side, u32, f64),
}

#[derive(Clone)]
enum Target {
    File(Vec<u8>),
    Line(Vec<u8>, Side, u32),
}

#[derive(Clone)]
pub struct ReviewList(Rc<State>);

/// For what the list itself keeps.
pub struct WeakList(Weak<State>);

impl WeakList {
    pub fn upgrade(&self) -> Option<ReviewList> {
        self.0.upgrade().map(ReviewList)
    }
}

struct State {
    scroll: ScrollController,
    laid: RefCell<Option<Rc<Laid>>>,
    height: Cell<f32>,
    target: RefCell<Option<Target>>,
    lanes: RefCell<BTreeMap<Rc<[u8]>, [Lane; 2]>>,
    /// The name that stays at the top while its file is read.
    pinned: RefCell<Option<(usize, Widget)>>,
    revision: Signal<u64>,
    moved: RefCell<Option<Rc<dyn Fn()>>>,
}

impl ReviewList {
    pub fn new() -> Self {
        Self(Rc::new(State {
            scroll: ScrollController::new(),
            laid: RefCell::default(),
            height: Cell::new(0.0),
            target: RefCell::default(),
            lanes: RefCell::default(),
            pinned: RefCell::default(),
            revision: Signal::new(0),
            moved: RefCell::default(),
        }))
    }

    pub fn weak(&self) -> WeakList {
        WeakList(Rc::downgrade(&self.0))
    }

    /// Call back whenever the list is scrolled, or moved to another place.
    pub fn on_scroll(&self, act: impl Fn() + 'static) -> incular::core::ChangeNotifierSubscription {
        let act: Rc<dyn Fn()> = Rc::new(act);
        self.0.moved.replace(Some(act.clone()));
        self.0.scroll.add_position_listener(move || act())
    }

    /// Start over at the top, for another list of files.
    pub fn reset(&self) {
        self.0.laid.take();
        self.0.target.take();
        self.0.lanes.borrow_mut().clear();
        self.0.scroll.jump_to(0.0);
    }

    /// Files on screen, or a screen or two away.
    pub fn window(&self) -> Range<usize> {
        let laid = self.0.laid.borrow();
        let Some(laid) = laid.as_ref().filter(|laid| !laid.files.is_empty()) else {
            return 0..16;
        };
        let top = f64::from(self.0.scroll.diagnostic_pixels());
        let height = f64::from(self.0.height.get());
        let first = laid.file_at(top - height).unwrap_or(0);
        let last = laid.file_at(top + height * 3.0).unwrap_or(0);
        first..last + 1
    }

    /// The file at the top of the pane.
    pub fn current(&self) -> Option<Rc<[u8]>> {
        let laid = self.0.laid.borrow().clone()?;
        let top = f64::from(self.0.scroll.diagnostic_pixels());
        Some(laid.files[laid.file_at(top)?].path.clone())
    }

    /// Bring a file's name to the top.
    pub fn show_file(&self, path: &[u8]) {
        self.0.target.replace(Some(Target::File(path.to_vec())));
        self.0
            .revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    /// Bring a line to the middle, once its file is read. This is for the
    /// build that also makes the view, which then goes there.
    pub fn aim_at_line(&self, path: &[u8], side: Side, number: u32) {
        let target = Target::Line(path.to_vec(), side, number);
        self.0.target.replace(Some(target));
    }

    fn landing(&self, laid: &Laid) -> Option<f64> {
        let target = self.0.target.borrow().clone()?;
        let top = match &target {
            Target::File(path) => laid.place_of(path).map(|file| laid.tops[file]),
            Target::Line(path, side, number) => {
                let file = laid.place_of(path)?;
                let top = laid.line_top(file, *side, *number)?;
                let height = f64::from(self.0.height.get());
                // A line that can be read already stays where it is.
                let now = f64::from(self.0.scroll.diagnostic_pixels());
                let seen = now + HEADER..now + height - 20.0;
                Some(if seen.contains(&top) {
                    now
                } else {
                    top - (height / 2.0 - 10.0).max(HEADER)
                })
            }
        };
        self.0.target.take();
        top
    }

    fn anchor(&self, laid: &Laid) -> Option<Anchor> {
        let top = f64::from(self.0.scroll.diagnostic_pixels());
        if top <= 0.0 {
            return None;
        }
        let file = laid.file_at(top)?;
        let below = top - laid.tops[file];
        if let LaidBody::Rows(rows, _, notes) = &laid.bodies[file] {
            let above = HEADER + *notes as f64 * NOTE;
            let seen = rows.row_at((below - above).max(0.0) as u32);
            if below >= above
                && let Some((row, row_top)) = seen
            {
                // The first line from there, if a gap is at the top.
                let mut row_top = row_top;
                for row in rows.rows.rows(row..row + 3) {
                    for side in [Side::New, Side::Old] {
                        if let Some(number) = crate::review_file::number(&row.kind, side) {
                            let from = below - above - f64::from(row_top);
                            return Some(Anchor::Line(file, side, number, from));
                        }
                    }
                    row_top += rows.file.row_height(&row, rows.wrap());
                }
            }
        }
        Some(Anchor::File(file, below))
    }

    /// Where the same place is now.
    fn hold(&self, before: &Laid, laid: &Laid) -> Option<f64> {
        let now = |file: usize| laid.place_of(&before.files[file].path);
        match self.anchor(before)? {
            Anchor::Line(file, side, number, below) => {
                let place = now(file)?;
                let line = laid.line_top(place, side, number);
                // A file that was closed leaves its name at the top.
                Some(line.map_or(laid.tops[place], |top| top + below))
            }
            Anchor::File(file, below) => {
                let place = now(file)?;
                let height = laid.tops[place + 1] - laid.tops[place];
                Some(laid.tops[place] + if below < height { below } else { 0.0 })
            }
        }
    }

    fn lay(&self, files: &Rc<[ListFile]>, look: Look, width: f32) -> Laid {
        let mut lanes = self.0.lanes.borrow_mut();
        let (mut top, mut item) = (0.0, 0);
        let (mut tops, mut firsts) = (vec![top], vec![item]);
        let mut bodies = Vec::with_capacity(files.len());
        for file in files.iter() {
            let (body, height, items) = match &file.body {
                Body::Closed => (LaidBody::Closed, 0.0, 0),
                Body::Note(_) => (LaidBody::One(NOTE), NOTE, 1),
                Body::Waiting(lines) => {
                    let height = f64::from((*lines).clamp(2, 50_000)) * 20.0;
                    (LaidBody::One(height), height, 1)
                }
                Body::Rows {
                    notes,
                    file: review,
                    find,
                    gap,
                } => {
                    let rows = FileRows::new(
                        review.clone(),
                        look,
                        width,
                        lanes.entry(file.path.clone()).or_default().clone(),
                        find.clone(),
                        gap.clone(),
                    );
                    let pages = rows.pages();
                    let height = notes.len() as f64 * NOTE + f64::from(pages.height());
                    let items = notes.len() + pages.len();
                    (LaidBody::Rows(rows, pages, notes.len()), height, items)
                }
            };
            top += HEADER + height;
            item += 1 + items;
            tops.push(top);
            firsts.push(item);
            bodies.push(body);
        }
        Laid {
            files: files.clone(),
            bodies,
            tops,
            firsts,
        }
    }

    pub fn view(&self, files: Rc<[ListFile]>, look: Look) -> Widget {
        let list = self.clone();
        LayoutBuilder::new(move |_, bounds| {
            list.0.revision.get();
            let (width, height) = (bounds.max_width(), bounds.max_height());
            list.0.height.set(height);
            let laid = Rc::new(list.lay(&files, look, width));
            let before = list.0.laid.replace(Some(laid.clone()));
            let wanted = list
                .landing(&laid)
                .or_else(|| list.hold(before.as_deref()?, &laid));
            if let Some(wanted) = wanted {
                let most = (laid.end() - f64::from(height)).max(0.0);
                let now = list.0.scroll.diagnostic_pixels();
                let step = wanted.clamp(0.0, most) as f32 - now;
                list.0.scroll.apply_layout_correction_by(step);
                if let Some(moved) = list.0.moved.borrow().clone().filter(|_| step != 0.0) {
                    add_post_frame_callback(move |_| moved());
                }
            }
            list.0.pinned.take();
            list.items(laid)
        })
        .into()
    }

    fn items(&self, laid: Rc<Laid>) -> Widget {
        let (extents, keys, shown) = (laid.clone(), laid.clone(), laid.clone());
        let count = laid.firsts.last().copied().unwrap_or(0);
        let view = ListView::builder(count, move |item| Self::item(&shown, item))
            .item_extent_builder(move |item| extents.extent(item) as f32)
            .find_child_index_callback(move |key| {
                let file = keys
                    .files
                    .iter()
                    .position(|file| *key == file.name.as_str().into())?;
                Some(keys.firsts[file])
            })
            .controller(self.0.scroll.clone());
        let list = self.clone();
        // The name of the file at the top is for the eye and the pointer.
        // The one in the list is there for everything else.
        let pinned = Builder::new(move |_| {
            let top = f64::from(list.0.scroll.offset());
            let file = laid.file_at(top).filter(|file| {
                let below = top - laid.tops[*file];
                below > 0.0 && !matches!(laid.bodies[*file], LaidBody::Closed)
            });
            let Some(file) = file else {
                return SizedBox::shrink().into();
            };
            let mut kept = list.0.pinned.borrow_mut();
            let header = match &*kept {
                Some((known, header)) if *known == file => header.clone(),
                _ => {
                    let header: Widget = ExcludeFocus::new((laid.files[file].header)()).into();
                    let header = header.exclude_semantics();
                    *kept = Some((file, header.clone()));
                    header
                }
            };
            let pushed = (laid.tops[file + 1] - top - HEADER).min(0.0);
            Transform::translation(Offset::new(0.0, pushed as f32), header).into()
        });
        ClipRect::new(
            Stack::new([
                Widget::from(view),
                Positioned::new(pinned).left(0.0).right(0.0).top(0.0).into(),
            ])
            .fit(incular::widgets::StackFit::Expand),
        )
        .into()
    }

    fn item(laid: &Rc<Laid>, item: usize) -> Widget {
        let (file, kind) = laid.find(item);
        let listed = &laid.files[file];
        match (kind, &listed.body, &laid.bodies[file]) {
            (Item::Header, ..) => (listed.header)().with_key(listed.name.as_str()),
            (Item::Note(note), Body::Rows { notes, .. }, _) => message(&notes[note]),
            (Item::Note(_), Body::Note(text), _) => message(text),
            (Item::Note(_), ..) => message("Loading diff…"),
            (Item::Page(page), _, LaidBody::Rows(rows, pages, _)) => {
                let Some(page) = pages.page(page) else {
                    return SizedBox::shrink().into();
                };
                let rows = rows.clone();
                // The code's colors come later, and only this is made again.
                Builder::new(move |_| rows.page(page.rows.clone())).into()
            }
            (Item::Page(_), ..) => SizedBox::shrink().into(),
        }
    }
}

/// A line of words, always of the same height.
pub fn message(text: &str) -> Widget {
    Container::new()
        .height(NOTE as f32)
        .color(page_color())
        .padding(EdgeInsets::symmetric(12.0, 8.0))
        .child(
            Text::new(text)
                .style(
                    crate::typography::interface()
                        .font_size(12.0)
                        .line_height_absolute(16.0)
                        .color(muted_color()),
                )
                .soft_wrap(false)
                .max_lines(Some(1))
                .overflow(TextOverflow::Ellipsis),
        )
        .into()
}
