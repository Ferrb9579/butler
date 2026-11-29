//! Compact path navigator for the diff view. Selection opens and reveals
//! a diff header, not a file editor or a workspace write.
use crate::{
    empty_workspace::{INK, MUTED, PAGE},
    settings_icons::{file_tree_chevron, file_tree_file, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::diff_metadata::ChangeType;
use incular::{
    prelude::*,
    widgets::{EnsureVisible, GlobalKey, Scrollable, internal::ExplicitSemantics},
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
    bridge: RevealBridge,
}

impl Default for TreePanel {
    fn default() -> Self {
        Self {
            shown: Signal::new(false),
            folded: Signal::new(BTreeSet::new()),
            selected: Signal::new(None),
            keys: Default::default(),
            bridge: Default::default(),
        }
    }
}

impl TreePanel {
    pub fn bridge(&self) -> RevealBridge {
        self.bridge.clone()
    }

    pub fn reset_selection(&self) {
        self.folded.set(BTreeSet::new());
        self.selected.set(None);
        self.keys.borrow_mut().clear();
    }

    pub fn key_for(&self, path: &[u8]) -> GlobalKey {
        *self.keys.borrow_mut().entry(path.to_vec()).or_default()
    }

    fn reveal(&self, path: &[u8]) {
        self.selected.set(Some(path.to_vec()));
        let key = self.key_for(path);
        if let Some(dispatcher) = self.bridge.get() {
            dispatcher.dispatch(move |runtime| {
                if let Some(element) = runtime.tree().element_with_key(&key.into()) {
                    Scrollable::ensure_visible(runtime.tree(), element, EnsureVisible::new());
                }
            });
        }
    }

    pub fn view(&self, entries: &[Entry], width: f32, on_select: Rc<dyn Fn(&[u8])>) -> Widget {
        let model = groups(entries);
        let mut showing = Vec::new();
        let mut all = Vec::new();
        let folded = self.folded.get();
        let selected = self.selected.get();
        rows(&model, &[], 0, &folded, &mut showing);
        rows(&model, &[], 0, &BTreeSet::new(), &mut all);
        let directories: BTreeSet<_> = all
            .into_iter()
            .filter(|row| row.file.is_none())
            .map(|row| row.prefix)
            .collect();
        let mut controls: Vec<Widget> = vec![
            crate::empty_workspace::label("Files", 12.0, FontWeight::W500, INK),
            Expanded::new(SizedBox::shrink()).into(),
            Text::new(entries.len().to_string())
                .style(crate::typography::interface().font_size(12.0).color(MUTED))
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
                        MUTED,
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
        let mut widgets = Vec::with_capacity(showing.len());
        for row in showing {
            let path = row.prefix;
            let label = String::from_utf8_lossy(&row.label);
            let is_selected = row.file.is_some() && selected.as_deref() == Some(path.as_slice());
            let name = String::from_utf8_lossy(&path);
            let open = !folded.contains(&path);
            let color = match row.file.and_then(|entry| entry.change) {
                Some(ChangeType::New) => Color::rgba(4, 120, 87, 255),
                Some(ChangeType::Deleted) => Color::rgba(185, 28, 28, 255),
                Some(ChangeType::Change | ChangeType::RenameChanged | ChangeType::RenamePure) => {
                    Color::rgba(113, 113, 122, 255)
                }
                _ => INK,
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
                file_tree_file(Path::new(label.as_ref()), 16.0, MUTED)
            } else {
                file_tree_chevron(open, 16.0, MUTED)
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
            let button = Button::with_child(action.clone(), aligned.into())
                .style(
                    ButtonStyle::new()
                        .variant(ButtonVariant::Ghost)
                        .height(24.0)
                        .padding(EdgeInsets::ZERO)
                        .alignment(Alignment::CENTER_LEFT)
                        .background(if is_selected {
                            Color::rgba(224, 224, 224, 255)
                        } else {
                            Color::TRANSPARENT
                        }),
                )
                .on_click(move || {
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
            widgets.push(
                Widget::from(button).semantics(
                    ExplicitSemantics::new(SemanticRole::ListItem)
                        .label(action)
                        .state(SemanticState {
                            selected: is_selected,
                            has_selected_state: is_file,
                            expanded: (!is_file).then_some(open),
                            ..SemanticState::default()
                        }),
                ),
            );
        }
        Container::new()
            .width(width)
            .color(PAGE)
            .child(
                Column::new([
                    Widget::from(header),
                    Expanded::new(SingleChildScrollView::new(
                        Column::new(widgets).cross_axis_alignment(CrossAxisAlignment::Stretch),
                    ))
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
