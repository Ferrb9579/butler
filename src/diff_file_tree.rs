//! Compact path navigator for the diff view. Selection opens and reveals
//! a diff header, not a file editor or a workspace write.
use crate::{
    empty_workspace::{ink_color, muted_color, page_color},
    settings_icons::{file_tree_chevron, file_tree_file, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::diff_metadata::ChangeType;
use incular::{
    gestures::MouseCursor,
    prelude::*,
    widgets::{EnsureVisible, GlobalKey, HitTestBehavior, Scrollable, internal::ExplicitSemantics},
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::Path,
    rc::Rc,
    sync::{Arc, OnceLock},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub path: Vec<u8>,
    pub change: Option<ChangeType>,
}

#[derive(Default)]
struct Directory<'a> {
    folders: Vec<(usize, &'a [u8], Directory<'a>)>,
    leaves: Vec<(usize, &'a [u8], &'a Entry)>,
}

fn groups(entries: &[Entry]) -> Directory<'_> {
    let mut root = Directory::default();
    for (index, entry) in entries.iter().enumerate() {
        let mut segments = entry.path.split(|byte| *byte == b'/').peekable();
        let mut dir = &mut root;
        while let Some(part) = segments.next() {
            if segments.peek().is_none() {
                dir.leaves.push((index, part, entry));
                break;
            }
            let at = dir
                .folders
                .iter()
                .position(|(_, name, _)| *name == part)
                .unwrap_or_else(|| {
                    dir.folders.push((index, part, Directory::default()));
                    dir.folders.len() - 1
                });
            dir = &mut dir.folders[at].2;
        }
    }
    root
}

fn join(prefix: &[u8], leaf: &[u8]) -> Vec<u8> {
    if prefix.is_empty() {
        return leaf.to_vec();
    }
    [prefix, &[b'/'], leaf].concat()
}

struct TreeRow<'a> {
    prefix: Vec<u8>,
    label: Vec<u8>,
    depth: usize,
    file: Option<&'a Entry>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct RowKey {
    path: Vec<u8>,
    file: bool,
}

impl TreeRow<'_> {
    fn key(&self) -> RowKey {
        RowKey {
            path: self.prefix.clone(),
            file: self.file.is_some(),
        }
    }
}

struct NavRow {
    key: RowKey,
    depth: usize,
    expanded: bool,
}

#[derive(Debug, Eq, PartialEq)]
enum Nav {
    Focus(usize),
    SetFolder(bool),
    Stay,
}

fn navigation(rows: &[NavRow], current: usize, code: Code) -> Option<Nav> {
    let row = rows.get(current)?;
    Some(match code {
        Code::Home => Nav::Focus(0),
        Code::End => Nav::Focus(rows.len() - 1),
        Code::ArrowLeft if row.expanded => Nav::SetFolder(false),
        Code::ArrowLeft => rows[..current]
            .iter()
            .rposition(|parent| parent.depth < row.depth && !parent.key.file)
            .map_or(Nav::Stay, Nav::Focus),
        Code::ArrowRight if !row.key.file && !row.expanded => Nav::SetFolder(true),
        Code::ArrowRight | Code::ArrowDown => Nav::Focus((current + 1).min(rows.len() - 1)),
        Code::ArrowUp => Nav::Focus(current.saturating_sub(1)),
        _ => return None,
    })
}

#[derive(Clone)]
struct RowFocus {
    node: FocusNode,
    element: GlobalKey,
}

impl Default for RowFocus {
    fn default() -> Self {
        Self {
            node: FocusNode::new(),
            element: GlobalKey::default(),
        }
    }
}

fn rows<'a>(
    dir: &'a Directory<'a>,
    prefix: &[u8],
    depth: usize,
    folded: &BTreeSet<Vec<u8>>,
    result: &mut Vec<TreeRow<'a>>,
) {
    let order = dir
        .folders
        .iter()
        .enumerate()
        .map(|(slot, &(position, _, _))| (position, true, slot))
        .chain(
            dir.leaves
                .iter()
                .enumerate()
                .map(|(slot, &(position, _, _))| (position, false, slot)),
        );
    let mut order: Vec<_> = order.collect();
    order.sort_unstable_by_key(|(position, _, _)| *position);
    for (_, folder, slot) in order {
        if folder {
            let (_, name, first_child) = &dir.folders[slot];
            let mut child = first_child;
            let mut label = name.to_vec();
            // Merge only a chain of otherwise-empty directories.
            while child.folders.len() == 1 && child.leaves.is_empty() {
                let (_, next, descendants) = &child.folders[0];
                label = join(&label, next);
                child = descendants;
            }
            let path = join(prefix, &label);
            result.push(TreeRow {
                prefix: path.clone(),
                depth,
                label,
                file: None,
            });
            if !folded.contains(&path) {
                rows(child, &path, depth + 1, folded, result);
            }
        } else {
            let (_, label, entry) = dir.leaves[slot];
            result.push(TreeRow {
                prefix: entry.path.clone(),
                depth,
                label: label.to_vec(),
                file: Some(entry),
            });
        }
    }
}

pub type RevealBridge = Arc<OnceLock<UiDispatcher>>;

#[derive(Clone)]
pub struct TreePanel {
    pub shown: Signal<bool>,
    folded: Signal<BTreeSet<Vec<u8>>>,
    selected: Signal<Option<Vec<u8>>>,
    keys: Rc<RefCell<BTreeMap<Vec<u8>, GlobalKey>>>,
    tree_rows: Rc<RefCell<BTreeMap<RowKey, RowFocus>>>,
    active_row: Signal<Option<RowKey>>,
    focused: Signal<Option<RowKey>>,
    hovered: Signal<Option<RowKey>>,
    bridge: RevealBridge,
}

impl TreePanel {
    pub fn new(shown: bool) -> Self {
        Self {
            shown: Signal::new(shown),
            folded: Signal::new(BTreeSet::new()),
            selected: Signal::new(None),
            keys: Default::default(),
            tree_rows: Default::default(),
            active_row: Signal::new(None),
            focused: Signal::new(None),
            hovered: Signal::new(None),
            bridge: Default::default(),
        }
    }

    pub fn bridge(&self) -> RevealBridge {
        self.bridge.clone()
    }

    pub fn reset_selection(&self) {
        self.folded.set(BTreeSet::new());
        self.selected.set(None);
        self.keys.borrow_mut().clear();
        self.tree_rows.borrow_mut().clear();
        self.active_row.set(None);
        self.focused.set(None);
        self.hovered.set(None);
    }

    pub fn key_for(&self, path: &[u8]) -> GlobalKey {
        *self.keys.borrow_mut().entry(path.to_vec()).or_default()
    }

    fn row_focus(&self, key: &RowKey) -> RowFocus {
        self.tree_rows
            .borrow_mut()
            .entry(key.clone())
            .or_default()
            .clone()
    }

    fn focus_row(&self, key: &RowKey, scroll: bool) {
        let target = self.row_focus(key);
        self.active_row.set(Some(key.clone()));
        target.node.request_focus();
        if scroll {
            self.ensure_visible(target.element);
        }
    }

    fn ensure_visible(&self, key: GlobalKey) {
        if let Some(dispatcher) = self.bridge.get() {
            dispatcher.dispatch(move |runtime| {
                if let Some(element) = runtime.tree().element_with_key(&key.into()) {
                    Scrollable::ensure_visible(runtime.tree(), element, EnsureVisible::new());
                }
            });
        }
    }

    fn reveal(&self, path: &[u8]) {
        self.selected.set(Some(path.to_vec()));
        self.ensure_visible(self.key_for(path));
    }

    pub fn view(&self, entries: &[Entry], width: f32, on_select: Rc<dyn Fn(&[u8])>) -> Widget {
        let model = groups(entries);
        let mut showing = Vec::new();
        let mut all = Vec::new();
        let folded = self.folded.get();
        let selected = self.selected.get();
        rows(&model, &[], 0, &folded, &mut showing);
        rows(&model, &[], 0, &BTreeSet::new(), &mut all);
        let all_keys: BTreeSet<_> = all.iter().map(TreeRow::key).collect();
        self.tree_rows
            .borrow_mut()
            .retain(|key, _| all_keys.contains(key));
        let directories: BTreeSet<_> = all
            .into_iter()
            .filter(|row| row.file.is_none())
            .map(|row| row.prefix)
            .collect();
        let mut controls: Vec<Widget> = vec![
            crate::empty_workspace::label("Files", 12.0, FontWeight::W500, ink_color()),
            Expanded::new(SizedBox::shrink()).into(),
            Text::new(entries.len().to_string())
                .style(
                    crate::typography::interface()
                        .font_size(12.0)
                        .color(muted_color()),
                )
                .into(),
        ];
        if !directories.is_empty() {
            let all_open = !directories
                .iter()
                .any(|directory| folded.contains(directory));
            let fold = self.folded.clone();
            controls.push(
                Button::with_child(
                    if all_open {
                        "Collapse all diff folders"
                    } else {
                        "Expand all diff folders"
                    },
                    icon(
                        if all_open {
                            "chevrons-down-up"
                        } else {
                            "chevrons-up-down"
                        },
                        14.0,
                        muted_color(),
                    ),
                )
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .fixed_size(Size::new(24.0, 24.0))
                        .padding(EdgeInsets::ZERO),
                )
                .on_click(move || {
                    fold.update(|paths| {
                        if directories
                            .iter()
                            .any(|directory| paths.contains(directory))
                        {
                            paths.retain(|path| !directories.contains(path));
                        } else {
                            paths.extend(directories.iter().cloned());
                        }
                    });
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
        let navigation_rows: Rc<Vec<_>> = Rc::new(
            showing
                .iter()
                .map(|row| NavRow {
                    key: row.key(),
                    depth: row.depth,
                    expanded: row.file.is_none() && !folded.contains(&row.prefix),
                })
                .collect(),
        );
        let active_row = self.active_row.get();
        let focused_row = self.focused.get();
        let hovered_row = self.hovered.get();
        let tab_index = active_row
            .as_ref()
            .and_then(|active| navigation_rows.iter().position(|row| &row.key == active))
            .unwrap_or(0);
        let mut widgets = Vec::with_capacity(showing.len());
        for (index, row) in showing.into_iter().enumerate() {
            let key = row.key();
            let path = row.prefix;
            let label = String::from_utf8_lossy(&row.label);
            let is_selected = row.file.is_some() && selected.as_deref() == Some(path.as_slice());
            let name = String::from_utf8_lossy(&path);
            let open = !folded.contains(&path);
            let color = match row.file.and_then(|entry| entry.change) {
                Some(ChangeType::New) => crate::theme::added(Color::rgba(4, 120, 87, 255)),
                Some(ChangeType::Deleted) => crate::theme::removed(Color::rgba(185, 28, 28, 255)),
                Some(ChangeType::Change | ChangeType::RenameChanged | ChangeType::RenamePure) => {
                    crate::theme::rgba(113, 113, 122, 255)
                }
                _ => ink_color(),
            };
            let action = if row.file.is_some() {
                format!("Reveal {name} in diff")
            } else {
                format!(
                    "{} diff folder {name}",
                    if open { "Collapse" } else { "Expand" }
                )
            };
            let leading = if row.file.is_some() {
                file_tree_file(Path::new(label.as_ref()), 16.0, muted_color())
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
                            Text::new(label.as_ref())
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
            let panel = self.clone();
            let callback = on_select.clone();
            let is_file = row.file.is_some();
            let target = self.row_focus(&key);
            let click_key = key.clone();
            let activate = Rc::new(move || {
                panel.focus_row(&click_key, false);
                if is_file {
                    callback(&path);
                    panel.reveal(&path);
                } else {
                    panel.folded.update(|folded| {
                        if !folded.remove(&path) {
                            folded.insert(path.clone());
                        }
                    });
                }
            });
            let hover_in = self.hovered.clone();
            let hover_out = self.hovered.clone();
            let entered_key = key.clone();
            let exited_key = key.clone();
            let focused = focused_row.as_ref() == Some(&key);
            let hover = hovered_row.as_ref() == Some(&key);
            let appearance = Container::new()
                .height(24.0)
                .decoration(
                    BoxDecoration::new()
                        .color(if is_selected {
                            crate::theme::rgba(24, 24, 27, 31)
                        } else if hover {
                            crate::theme::rgba(24, 24, 27, 18)
                        } else {
                            Color::TRANSPARENT
                        })
                        .border(if focused {
                            Border::new(1.0, crate::theme::rgba(0, 159, 255, 255))
                        } else {
                            Border::new(1.0, Color::TRANSPARENT)
                        })
                        .border_radius(BorderRadius::all(Radius::circular(8.0))),
                )
                .child(aligned);
            let tap = activate.clone();
            let region = MouseRegion::new(
                GestureDetector::new(appearance)
                    .behavior(HitTestBehavior::Opaque)
                    .on_tap(move || tap()),
            )
            .cursor(MouseCursor::Click)
            .on_enter(move |_| {
                hover_in.set(Some(entered_key.clone()));
            })
            .on_exit(move |_| {
                if hover_out.get().as_ref() == Some(&exited_key) {
                    hover_out.set(None);
                }
            });
            let focus_changed = self.focused.clone();
            let focus_active = self.active_row.clone();
            let focus_key = key.clone();
            let key_panel = self.clone();
            let key_nav = navigation_rows.clone();
            let enter = activate.clone();
            let row = Focus::new(region)
                .node(target.node.clone())
                .skip_traversal(index != tab_index)
                .include_semantics(false)
                .on_focus_change(move |focused| {
                    if focused {
                        focus_active.set(Some(focus_key.clone()));
                        focus_changed.set(Some(focus_key.clone()));
                    } else if focus_changed.get().as_ref() == Some(&focus_key) {
                        focus_changed.set(None);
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
                    match navigation(&key_nav, index, event.code) {
                        Some(Nav::Focus(next)) => key_panel.focus_row(&key_nav[next].key, true),
                        Some(Nav::SetFolder(expanded)) => key_panel.folded.update(|folded| {
                            let path = &key_nav[index].key.path;
                            if expanded {
                                folded.remove(path);
                            } else {
                                folded.insert(path.clone());
                            }
                        }),
                        Some(Nav::Stay) => {}
                        None => return KeyEventResult::Ignored,
                    }
                    KeyEventResult::Handled
                });
            let semantic_focus = target.node.clone();
            let mut semantics = Semantics::new(row)
                .role(SemanticRole::ListItem)
                .label(action)
                .enabled(true)
                .focusable(true)
                .focused(focused)
                .on_focus(move || {
                    semantic_focus.request_focus();
                })
                .on_tap(move || activate());
            semantics = if is_file {
                semantics.selected(is_selected)
            } else {
                semantics.expanded(open)
            };
            widgets.push(Widget::from(semantics).with_key(target.element));
        }
        Container::new()
            .width(width)
            .color(page_color())
            .child(
                Column::new([
                    Widget::from(header),
                    Expanded::new(
                        Widget::from(SingleChildScrollView::new(
                            Column::new(widgets).cross_axis_alignment(CrossAxisAlignment::Stretch),
                        ))
                        .semantics(
                            ExplicitSemantics::new(SemanticRole::List).label("Changes files"),
                        ),
                    )
                    .into(),
                ])
                .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_parent_is_the_compact_folder_even_when_a_file_shares_its_path() {
        let row = |path: &[u8], file, depth, expanded| NavRow {
            key: RowKey {
                path: path.to_vec(),
                file,
            },
            depth,
            expanded,
        };
        let mut visible = vec![
            row(b"src/nested", false, 0, true),
            row(b"src/nested/child.rs", true, 1, false),
            row(b"src/nested", true, 0, false),
        ];
        assert_ne!(visible[0].key, visible[2].key);
        assert_eq!(
            navigation(&visible, 1, Code::ArrowLeft),
            Some(Nav::Focus(0))
        );
        assert_eq!(
            navigation(&visible, 0, Code::ArrowLeft),
            Some(Nav::SetFolder(false))
        );
        assert_eq!(
            navigation(&visible, 0, Code::ArrowRight),
            Some(Nav::Focus(1))
        );
        assert_eq!(navigation(&visible, 2, Code::Home), Some(Nav::Focus(0)));
        assert_eq!(navigation(&visible, 0, Code::End), Some(Nav::Focus(2)));
        visible[0].expanded = false;
        visible.remove(1);
        assert_eq!(
            navigation(&visible, 0, Code::ArrowRight),
            Some(Nav::SetFolder(true))
        );
        assert_eq!(
            navigation(&visible, 1, Code::ArrowDown),
            Some(Nav::Focus(1))
        );
        assert_eq!(navigation(&visible, 1, Code::Escape), None);
    }

    #[test]
    fn paths_remain_distinct_when_a_file_and_a_folder_share_a_name() {
        let entries: Vec<_> = [b"README.md".as_slice(), b"src/nested/a.rs", b"src"]
            .into_iter()
            .map(|path| Entry {
                path: path.to_vec(),
                change: None,
            })
            .collect();
        let model = groups(&entries);
        let mut visible = Vec::new();
        rows(&model, &[], 0, &BTreeSet::new(), &mut visible);
        assert_eq!(
            visible
                .iter()
                .map(|row| (row.prefix.as_slice(), row.depth, row.file.is_some()))
                .collect::<Vec<_>>(),
            [
                (b"README.md".as_slice(), 0, true),
                (b"src/nested".as_slice(), 0, false),
                (b"src/nested/a.rs".as_slice(), 1, true),
                (b"src".as_slice(), 0, true),
            ]
        );
        visible.clear();
        rows(
            &model,
            &[],
            0,
            &BTreeSet::from([b"src/nested".to_vec()]),
            &mut visible,
        );
        assert_eq!(visible.len(), 3);
        assert_eq!(visible.last().unwrap().file.unwrap().path, b"src");
    }
}
