//! Compact path navigator for a list of changed files. Selection opens and
//! reveals a diff header, not a file editor or a workspace write.
//!
//! Only the rows on screen are made, whatever the number of files. The rows
//! come from `butler_trees`.
use crate::{
    empty_workspace::{ink_color, muted_color, page_color},
    settings_icons::{file_tree_chevron, file_tree_file, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::diff_metadata::ChangeType;
use butler_trees::{Entry as TreeEntry, Expansion, NodeId, Options, Order, Row as TreeRow, Tree};
use incular::{
    gestures::MouseCursor,
    prelude::*,
    widgets::{HitTestBehavior, KeepAlive, internal::ExplicitSemantics},
};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
};

const ROW_HEIGHT: f32 = 24.0;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub path: Vec<u8>,
    pub change: Option<ChangeType>,
}

/// The tree of one list of files, in the order Git gave them.
struct Model {
    entries: Rc<[Entry]>,
    tree: Tree<Option<ChangeType>>,
    /// Closed folders by path, so that they stay closed in the next list.
    folded: BTreeSet<Vec<u8>>,
}

const OPTIONS: Options = Options {
    order: Order::AsGiven,
    expansion: Expansion::Open,
    flatten: true,
};

impl Default for Model {
    fn default() -> Self {
        Self {
            entries: Rc::new([]),
            tree: Tree::new(OPTIONS),
            folded: BTreeSet::new(),
        }
    }
}

impl Model {
    /// Whether the rows now are others than before.
    fn take(&mut self, entries: &Rc<[Entry]>) -> bool {
        if Rc::ptr_eq(&self.entries, entries) || self.entries == *entries {
            return false;
        }
        self.entries = entries.clone();
        self.rebuild();
        true
    }

    fn rebuild(&mut self) {
        // Git names each path once. A list that repeats one shows it once.
        let mut seen = BTreeSet::new();
        let files = self
            .entries
            .iter()
            .filter(|entry| seen.insert(entry.path.as_slice()))
            .map(|entry| TreeEntry::File(&entry.path, entry.change));
        self.tree = Tree::build(OPTIONS, files).unwrap_or_else(|_| Tree::new(OPTIONS));
        for folder in &self.folded {
            let _ = self.tree.collapse(folder);
        }
    }

    fn set_expanded(&mut self, folder: NodeId, expanded: bool) {
        let path = self.tree.path(folder);
        if expanded {
            self.folded.remove(&path);
        } else {
            self.folded.insert(path);
        }
        self.tree.set_expanded(folder, expanded);
    }

    fn set_all_expanded(&mut self, expanded: bool) {
        self.folded = if expanded {
            BTreeSet::new()
        } else {
            let folders = self.tree.row_folders();
            folders.map(|id| self.tree.path(id)).collect()
        };
        self.rebuild();
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Nav {
    Focus(usize),
    SetFolder(bool),
    Stay,
}

fn navigation<T>(tree: &Tree<T>, current: usize, code: Code) -> Option<Nav> {
    let row = tree.row_at(current)?;
    let last = tree.visible_len() - 1;
    Some(match code {
        Code::Home => Nav::Focus(0),
        Code::End => Nav::Focus(last),
        Code::ArrowLeft if row.is_expanded() => Nav::SetFolder(false),
        Code::ArrowLeft => tree
            .context(current)
            .and_then(|context| Some(context.ancestors.last()?.index))
            .map_or(Nav::Stay, Nav::Focus),
        Code::ArrowRight if row.is_folder() && !row.is_expanded() => Nav::SetFolder(true),
        Code::ArrowRight | Code::ArrowDown => Nav::Focus((current + 1).min(last)),
        Code::ArrowUp => Nav::Focus(current.saturating_sub(1)),
        _ => return None,
    })
}

type Select = Rc<dyn Fn(&[u8])>;

#[derive(Clone)]
pub struct TreePanel {
    pub shown: Signal<bool>,
    model: Rc<RefCell<Model>>,
    revision: Signal<u64>,
    selected: Signal<Option<Vec<u8>>>,
    nodes: Rc<RefCell<BTreeMap<NodeId, FocusNode>>>,
    /// The row that Tab comes to. It stays mounted when it is scrolled away.
    active: Rc<Cell<Option<NodeId>>>,
    scroll: ScrollController,
}

impl TreePanel {
    pub fn new(shown: bool) -> Self {
        Self {
            shown: Signal::new(shown),
            model: Rc::default(),
            revision: Signal::new(0),
            selected: Signal::new(None),
            nodes: Rc::default(),
            active: Rc::default(),
            scroll: ScrollController::new(),
        }
    }

    pub fn reset_selection(&self) {
        *self.model.borrow_mut() = Model::default();
        self.selected.set(None);
        self.nodes.borrow_mut().clear();
        self.active.set(None);
        self.scroll.jump_to(0.0);
        self.changed();
    }

    fn changed(&self) {
        self.revision
            .update(|revision| *revision = revision.wrapping_add(1));
    }

    /// Show which file is being read, without moving the keyboard.
    pub fn mark(&self, path: &[u8]) {
        if self.selected.get().as_deref() != Some(path) {
            self.selected.set(Some(path.to_vec()));
        }
    }

    fn node(&self, id: NodeId) -> FocusNode {
        self.nodes.borrow_mut().entry(id).or_default().clone()
    }

    fn focus_row(&self, index: usize) {
        let id = self.model.borrow().tree.row_at(index).map(|row| row.id);
        let Some(id) = id else {
            return;
        };
        let top = index as f32 * ROW_HEIGHT;
        let (offset, height) = (self.scroll.offset(), self.scroll.viewport_extent());
        if top < offset {
            self.scroll.jump_to(top);
        } else if height > 0.0 && top + ROW_HEIGHT > offset + height {
            self.scroll.jump_to(top + ROW_HEIGHT - height);
        }
        self.active.set(Some(id));
        self.changed();
        self.node(id).request_focus();
    }

    fn activate(&self, id: NodeId, select: &Select) {
        self.active.set(Some(id));
        self.changed();
        self.node(id).request_focus();
        let mut model = self.model.borrow_mut();
        let path = model.tree.path(id);
        if model.tree.is_folder(id) {
            let open = model.tree.is_expanded(id);
            model.set_expanded(id, !open);
            drop(model);
            self.changed();
        } else {
            drop(model);
            self.mark(&path);
            select(&path);
        }
    }

    fn key(&self, id: NodeId, code: Code) -> KeyEventResult {
        let step = {
            let model = self.model.borrow();
            let index = model.tree.index_of(id);
            index.and_then(|index| navigation(&model.tree, index, code))
        };
        match step {
            Some(Nav::Focus(next)) => self.focus_row(next),
            Some(Nav::SetFolder(expanded)) => {
                self.model.borrow_mut().set_expanded(id, expanded);
                self.changed();
            }
            Some(Nav::Stay) => {}
            None => return KeyEventResult::Ignored,
        }
        KeyEventResult::Handled
    }

    /// The files that the next view shows.
    pub fn take(&self, entries: &Rc<[Entry]>) {
        if self.model.borrow_mut().take(entries) {
            self.nodes.borrow_mut().clear();
            self.active.set(None);
        }
    }

    pub fn view(&self, entries: &Rc<[Entry]>, width: f32, on_select: Select) -> Widget {
        self.take(entries);
        let panel = self.clone();
        // Opening a folder or moving between rows makes only this again.
        let body = Builder::new(move |_| panel.body(&on_select));
        Container::new()
            .width(width)
            .color(page_color())
            .child(body)
            .into()
    }

    fn body(&self, on_select: &Select) -> Widget {
        self.revision.get();
        let model = self.model.borrow();
        let mut controls: Vec<Widget> = vec![
            crate::empty_workspace::label("Files", 12.0, FontWeight::W500, ink_color()),
            Expanded::new(SizedBox::shrink()).into(),
            Text::new(model.entries.len().to_string())
                .style(
                    crate::typography::interface()
                        .font_size(12.0)
                        .color(muted_color()),
                )
                .into(),
        ];
        if model.tree.has_folders() {
            let all_open = !model.tree.any_collapsed();
            let panel = self.clone();
            let (label, glyph) = if all_open {
                ("Collapse all diff folders", "chevrons-down-up")
            } else {
                ("Expand all diff folders", "chevrons-up-down")
            };
            controls.push(
                Button::with_child(label, icon(glyph, 14.0, muted_color()))
                    .style(
                        ButtonStyle::new()
                            .variant(ButtonVariant::Ghost)
                            .fixed_size(Size::new(24.0, 24.0))
                            .padding(EdgeInsets::ZERO),
                    )
                    .on_click(move || {
                        panel.model.borrow_mut().set_all_expanded(!all_open);
                        panel.nodes.borrow_mut().clear();
                        panel.active.set(None);
                        panel.changed();
                    })
                    .into(),
            );
        }
        let header = Container::new()
            .height(28.0)
            .padding(EdgeInsets::symmetric(8.0, 0.0))
            .child(
                Row::new(controls)
                    .spacing(4.0)
                    .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let count = model.tree.visible_len();
        let active = self
            .active
            .get()
            .filter(|id| model.tree.index_of(*id).is_some())
            .or_else(|| Some(model.tree.row_at(0)?.id));
        drop(model);
        let panel = self.clone();
        let select = on_select.clone();
        let list = ListView::builder(count, move |index| {
            let model = panel.model.borrow();
            match model.tree.row_at(index) {
                Some(row) => panel.row(&row, active == Some(row.id), &select),
                None => SizedBox::shrink().into(),
            }
        })
        .item_extent(ROW_HEIGHT)
        .controller(self.scroll.clone());
        Column::new([
            Widget::from(header),
            Expanded::new(
                Widget::from(list)
                    .semantics(ExplicitSemantics::new(SemanticRole::List).label("Changes files")),
            )
            .into(),
        ])
        .cross_axis_alignment(CrossAxisAlignment::Stretch)
        .into()
    }

    fn row(
        &self,
        row: &TreeRow<'_, Option<ChangeType>>,
        takes_tab: bool,
        on_select: &Select,
    ) -> Widget {
        let id = row.id;
        let path = row.path();
        let name = String::from_utf8_lossy(path.strip_suffix(b"/").unwrap_or(&path)).into_owned();
        let label = String::from_utf8_lossy(&row.label()).into_owned();
        let (is_file, open) = (!row.is_folder(), row.is_expanded());
        let change = match row.kind {
            butler_trees::RowKind::File(change) => *change,
            butler_trees::RowKind::Folder { .. } => None,
        };
        let color = match change {
            Some(ChangeType::New) => crate::theme::added(Color::rgba(4, 120, 87, 255)),
            Some(ChangeType::Deleted) => crate::theme::removed(Color::rgba(185, 28, 28, 255)),
            Some(ChangeType::Change | ChangeType::RenameChanged | ChangeType::RenamePure) => {
                crate::theme::rgba(113, 113, 122, 255)
            }
            None => ink_color(),
        };
        let action = if is_file {
            format!("Reveal {name} in diff")
        } else if open {
            format!("Collapse diff folder {name}")
        } else {
            format!("Expand diff folder {name}")
        };
        let leading = if is_file {
            file_tree_file(Path::new(&label), 16.0, muted_color())
        } else {
            file_tree_chevron(open, 16.0, muted_color())
        };
        let aligned = Container::new()
            .padding(EdgeInsets::only(
                11.0 + (row.depth.min(16) as f32) * 18.7,
                0.0,
                4.0,
                0.0,
            ))
            .child(
                Row::new([
                    leading,
                    Expanded::new(
                        Text::new(&label)
                            .style(
                                crate::typography::interface()
                                    .font_size(12.0)
                                    .line_height_absolute(20.0)
                                    .color(color),
                            )
                            .max_lines(Some(1))
                            .overflow(TextOverflow::Ellipsis),
                    )
                    .into(),
                ])
                .spacing(4.8)
                .cross_axis_alignment(CrossAxisAlignment::Center),
            );
        let (hovered, focused) = (Signal::new(false), Signal::new(false));
        let node = self.node(id);
        let is_selected = {
            let selected = self.selected.clone();
            let path = path.clone();
            move || is_file && selected.get().as_deref() == Some(path.as_slice())
        };
        let appearance = {
            let (hovered, focused) = (hovered.clone(), focused.clone());
            let is_selected = is_selected.clone();
            let aligned = Widget::from(aligned);
            Builder::new(move |_| {
                Container::new()
                    .height(ROW_HEIGHT)
                    .decoration(
                        BoxDecoration::new()
                            .color(if is_selected() {
                                crate::theme::rgba(24, 24, 27, 31)
                            } else if hovered.get() {
                                crate::theme::rgba(24, 24, 27, 18)
                            } else {
                                Color::TRANSPARENT
                            })
                            .border(Border::new(
                                1.0,
                                if focused.get() {
                                    crate::theme::rgba(0, 159, 255, 255)
                                } else {
                                    Color::TRANSPARENT
                                },
                            ))
                            .border_radius(BorderRadius::all(Radius::circular(8.0))),
                    )
                    .child(aligned.clone())
                    .into()
            })
        };
        let activate = {
            let (panel, select) = (self.clone(), on_select.clone());
            Rc::new(move || panel.activate(id, &select))
        };
        let tap = activate.clone();
        let exited = hovered.clone();
        let region = MouseRegion::new(
            GestureDetector::new(appearance)
                .behavior(HitTestBehavior::Opaque)
                .on_tap(move || tap()),
        )
        .cursor(MouseCursor::Click)
        .on_enter(move |_| {
            hovered.set(true);
        })
        .on_exit(move |_| {
            exited.set(false);
        });
        let (keys, enter) = (self.clone(), activate.clone());
        let (panel, has_focus) = (self.clone(), focused.clone());
        let row = Focus::new(region)
            .node(node.clone())
            .skip_traversal(!takes_tab)
            .include_semantics(false)
            .on_focus_change(move |gained| {
                has_focus.set(gained);
                if gained && panel.active.get() != Some(id) {
                    panel.active.set(Some(id));
                    panel.changed();
                }
            })
            .on_key_event(move |_, event| {
                if !event.state.is_down()
                    || event.is_composing
                    || event.modifiers.alt()
                    || event.modifiers.ctrl()
                    || event.modifiers.meta()
                    || event.modifiers.shift()
                {
                    return KeyEventResult::Ignored;
                }
                if matches!(event.code, Code::Enter | Code::Space) {
                    if !event.repeat {
                        enter();
                    }
                    return KeyEventResult::Handled;
                }
                keys.key(id, event.code)
            });
        let row = Widget::from(row);
        let described = Builder::new(move |_| {
            let (node, activate) = (node.clone(), activate.clone());
            let semantics = Semantics::new(row.clone())
                .role(SemanticRole::ListItem)
                .label(&action)
                .enabled(true)
                .focusable(true)
                .focused(focused.get())
                .on_focus(move || {
                    node.request_focus();
                })
                .on_tap(move || activate());
            if is_file {
                semantics.selected(is_selected()).into()
            } else {
                semantics.expanded(open).into()
            }
        });
        KeepAlive::new(takes_tab, described).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(paths: &[&[u8]]) -> Rc<[Entry]> {
        paths
            .iter()
            .map(|path| Entry {
                path: path.to_vec(),
                change: None,
            })
            .collect()
    }

    fn rows(model: &Model) -> Vec<(Vec<u8>, usize, bool)> {
        let rows = model.tree.rows(0..usize::MAX);
        rows.iter()
            .map(|row| (row.path(), row.depth, !row.is_folder()))
            .collect()
    }

    #[test]
    fn keyboard_parent_is_the_compact_folder_even_when_a_file_shares_its_path() {
        let mut model = Model::default();
        assert!(model.take(&entries(&[b"src/nested/child.rs", b"src/nested"])));
        // A folder called src now holds a folder and a file called nested.
        let src = model.tree.find(b"src/").unwrap();
        model.set_expanded(src, true);
        assert_eq!(
            navigation(&model.tree, 2, Code::ArrowLeft),
            Some(Nav::Focus(1))
        );
        assert_eq!(
            navigation(&model.tree, 1, Code::ArrowLeft),
            Some(Nav::SetFolder(false))
        );
        assert_eq!(
            navigation(&model.tree, 1, Code::ArrowRight),
            Some(Nav::Focus(2))
        );
        assert_eq!(navigation(&model.tree, 3, Code::Home), Some(Nav::Focus(0)));
        assert_eq!(navigation(&model.tree, 0, Code::End), Some(Nav::Focus(3)));
        assert_eq!(
            navigation(&model.tree, 3, Code::ArrowDown),
            Some(Nav::Focus(3))
        );
        let nested = model.tree.find(b"src/nested/").unwrap();
        model.set_expanded(nested, false);
        assert_eq!(
            navigation(&model.tree, 1, Code::ArrowRight),
            Some(Nav::SetFolder(true))
        );
        assert_eq!(
            navigation(&model.tree, 1, Code::ArrowDown),
            Some(Nav::Focus(2))
        );
        assert_eq!(
            navigation(&model.tree, 0, Code::ArrowUp),
            Some(Nav::Focus(0))
        );
        assert_eq!(navigation(&model.tree, 1, Code::Escape), None);
    }

    #[test]
    fn paths_remain_distinct_when_a_file_and_a_folder_share_a_name() {
        let mut model = Model::default();
        model.take(&entries(&[b"README.md", b"src/nested/a.rs", b"src"]));
        assert_eq!(
            rows(&model),
            [
                (b"README.md".to_vec(), 0, true),
                (b"src/nested/".to_vec(), 0, false),
                (b"src/nested/a.rs".to_vec(), 1, true),
                (b"src".to_vec(), 0, true),
            ]
        );
        let nested = model.tree.find(b"src/nested/").unwrap();
        model.set_expanded(nested, false);
        assert_eq!(rows(&model).len(), 3);
        assert_eq!(rows(&model)[2].0, b"src");
    }

    #[test]
    fn closed_folders_stay_closed_in_the_next_list() {
        let mut model = Model::default();
        let first = entries(&[b"a/1", b"a/2", b"b/1"]);
        assert!(model.take(&first) && !model.take(&first));
        let folder = model.tree.find(b"a/").unwrap();
        model.set_expanded(folder, false);
        model.take(&entries(&[b"b/1"]));
        model.take(&entries(&[b"b/1", b"a/3"]));
        assert_eq!(rows(&model).len(), 3);
        model.set_all_expanded(false);
        assert_eq!(rows(&model).len(), 2);
        // Folders that come later are open.
        model.take(&entries(&[b"b/1", b"a/3", b"c/1"]));
        assert_eq!(rows(&model).len(), 4);
        model.set_all_expanded(true);
        assert_eq!(rows(&model).len(), 6);
    }
}
