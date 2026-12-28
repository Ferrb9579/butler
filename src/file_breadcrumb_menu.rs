//! Scoped FileBreadcrumbs folder contents menu for the pinned desktop UI.
use crate::{
    empty_workspace::{muted_color, rule_color},
    file_explorer::{Explorer, Listing},
    settings_icons::{file_tree_file, icon},
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::project_file_views::ExplorerChildren;
use icu_collator::{
    Collator, CollatorBorrowed, CollatorPreferences,
    options::{CollatorOptions, Strength},
    preferences::CollationNumericOrdering,
};
use incular::{
    prelude::*,
    widgets::{
        BackdropFilter, ExcludeSemantics, MenuController, RawMenuAnchor, SelectionContainer,
        Semantics,
    },
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};

#[derive(Clone, Default)]
pub struct TrailMenus {
    menus: Rc<RefCell<BTreeMap<PathBuf, FolderMenu>>>,
}

#[derive(Clone)]
struct FolderMenu {
    anchor: MenuController,
    directory: Signal<PathBuf>,
    active_row: Signal<Option<usize>>,
    entry_direction: Signal<Option<bool>>,
    viewport: ScrollController,
    trigger: FocusNode,
    keyboard: FocusNode,
    order: Rc<RefCell<Option<FolderOrder>>>,
}

impl FolderMenu {
    fn new(directory: PathBuf) -> Self {
        Self {
            anchor: MenuController::new(),
            directory: Signal::new(directory),
            active_row: Signal::new(None),
            entry_direction: Signal::new(None),
            viewport: ScrollController::new(),
            trigger: FocusNode::new(),
            keyboard: FocusNode::new(),
            order: Default::default(),
        }
    }

    fn order(&self, children: &Rc<ExplorerChildren>) -> Rc<[usize]> {
        let mut cache = self.order.borrow_mut();
        if let Some(entry) = &*cache
            && Rc::ptr_eq(&entry.children, children)
        {
            return entry.indices.clone();
        }
        let sorted = FolderOrder::new(children.clone());
        let indices = sorted.indices.clone();
        *cache = Some(sorted);
        indices
    }

    fn choose_directory(&self, explorer: &Explorer, path: PathBuf) {
        explorer.request_breadcrumb_listing(&path, false);
        self.active_row.set(None);
        self.viewport.jump_to(0.0);
        self.directory.set(path);
    }
}

struct FolderOrder {
    children: Rc<ExplorerChildren>,
    indices: Rc<[usize]>,
}

impl FolderOrder {
    fn new(children: Rc<ExplorerChildren>) -> Self {
        let mut indices = (0..children.entries.len()).collect::<Vec<_>>();
        thread_local! {
            static COLLATOR: CollatorBorrowed<'static> = menu_collator(shell_locale().as_deref());
        }
        COLLATOR.with(|collator| {
            indices.sort_by(|&left, &right| {
                let left = &children.entries[left];
                let right = &children.entries[right];
                right.directory.cmp(&left.directory).then_with(|| {
                    fn name(path: &Path) -> &str {
                        path.file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default()
                    }
                    collator.compare(name(&left.path), name(&right.path))
                })
            });
        });
        Self {
            children,
            indices: indices.into(),
        }
    }
}

fn shell_locale() -> Option<String> {
    ["LC_ALL", "LC_COLLATE", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
}

fn menu_collator(unix_locale: Option<&str>) -> CollatorBorrowed<'static> {
    let mut preferences = unix_locale
        .and_then(|locale| locale.split(['.', '@']).next())
        .map(|locale| locale.replace('_', "-"))
        .and_then(|locale| locale.parse::<icu_locale::Locale>().ok())
        .map(CollatorPreferences::from)
        .unwrap_or_default();
    // Reference FileBreadcrumbs uses numeric: true and sensitivity: "base".
    preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    let mut options = CollatorOptions::default();
    options.strength = Some(Strength::Primary);
    Collator::try_new(preferences, options).unwrap_or_else(|_| {
        let mut root = CollatorPreferences::default();
        root.numeric_ordering = Some(CollationNumericOrdering::True);
        Collator::try_new(root, options).expect("compiled ICU root collation data")
    })
}

const MIN_WIDTH: f32 = 160.0;
const PADDING_AND_BORDER: f32 = 10.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const ROW_HEIGHT: f32 = 28.0;

pub fn chevron() -> Widget {
    icon(
        "chevron-right",
        14.0,
        crate::theme::rgba(113, 113, 122, 153),
    )
}

pub fn passive_arrow() -> Widget {
    Container::new()
        .width(16.0)
        .height(20.0)
        .margin(EdgeInsets::symmetric(2.0, 0.0))
        .alignment(Alignment::CENTER)
        .child(chevron())
        .into()
}

impl TrailMenus {
    pub fn arrow(
        &self,
        explorer: Explorer,
        project: &str,
        label: &str,
        folder: PathBuf,
        current: PathBuf,
        open: Rc<dyn Fn(PathBuf)>,
    ) -> Widget {
        let state = self
            .menus
            .borrow_mut()
            .entry(folder.clone())
            .or_insert_with(|| FolderMenu::new(folder.clone()))
            .clone();
        let click = state.clone();
        let click_explorer = explorer.clone();
        let root = folder.clone();
        let keyboard_trigger = state.clone();
        let keyboard_explorer = explorer.clone();
        let keyboard_folder = folder.clone();
        let focus_on_open = state.keyboard.clone();
        let project = project.to_owned();
        let trigger = Button::with_child(format!("Browse {label}"), chevron())
            .style(
                ButtonStyle::new()
                    .variant(ButtonVariant::Ghost)
                    .background(Color::TRANSPARENT)
                    .fixed_size(Size::new(16.0, 20.0))
                    .border_radius(4.0)
                    .padding(EdgeInsets::ZERO),
            )
            .on_click(move || {
                if click.anchor.is_open() {
                    click.anchor.close();
                } else {
                    click.entry_direction.set(None);
                    click.choose_directory(&click_explorer, folder.clone());
                    click.anchor.open(None);
                }
            });
        let trigger = Focus::new(trigger)
            .node(state.trigger.clone())
            .include_semantics(false)
            .skip_traversal(true)
            .on_key_event(move |_, event| {
                if !event.state.is_down() || event.is_composing {
                    return KeyEventResult::Ignored;
                }
                let descending = match event.code {
                    Code::ArrowUp => false,
                    Code::ArrowDown => true,
                    _ => return KeyEventResult::Ignored,
                };
                if !keyboard_trigger.anchor.is_open() {
                    keyboard_trigger.choose_directory(&keyboard_explorer, keyboard_folder.clone());
                    keyboard_trigger.entry_direction.set(Some(descending));
                    keyboard_trigger.anchor.open(None);
                }
                KeyEventResult::Handled
            });
        let close = state.anchor.clone();
        let panel = RawMenuAnchor::new(close.clone(), move |_, bounds| {
            let folder = state.directory.get();
            let mut rows = Vec::new();
            let go_back = folder.parent()
                .filter(|path| folder != root && path.starts_with(&root))
                .map(|parent| {
                    let back = parent.to_owned();
                    let display = name_or_project(&back, &project);
                    let menu = state.clone();
                    let browser = explorer.clone();
                    let action: Rc<dyn Fn()> = Rc::new(move || menu.choose_directory(&browser, back.clone()));
                    rows.push(MenuRow::item(format!("Back to {display}"), MenuIcon::Back, action.clone()));
                    rows.push(MenuRow::Separator);
                    action
                });
            match explorer.breadcrumb_listing(&folder) {
                Listing::Pending => rows.push(MenuRow::notice("Loading folder…")),
                Listing::Failed(_) => {
                    let browser = explorer.clone();
                    rows.push(MenuRow::item("Retry loading folder", MenuIcon::Retry,
                        Rc::new(move || browser.request_breadcrumb_listing(&folder, true))));
                }
                Listing::Ready(children) => {
                    if children.entries.is_empty() {
                        rows.push(MenuRow::notice(if children.truncated {
                            "No entries from this folder are available in the partial workspace index."
                        } else {
                            "This folder is empty."
                        }));
                    }
                    // The descriptor-based enumeration excludes symlinks. Build
                    // the visible widgets lazily without imposing a second cap.
                    for &index in state.order(&children).iter() {
                        let entry = &children.entries[index];
                        let path = entry.path.clone();
                        let label = name_or_project(&path, &project);
                        if entry.directory {
                            let menu = state.clone();
                            let browser = explorer.clone();
                            rows.push(MenuRow::item(label, MenuIcon::Folder(path.clone()),
                                Rc::new(move || menu.choose_directory(&browser, path.clone()))));
                        } else {
                            let invoke = open.clone();
                            let dismiss = close.clone();
                            rows.push(MenuRow::file(label, path.clone(), path == current,
                                Rc::new(move || { dismiss.close(); invoke(path.clone()); })));
                        }
                    }
                    if children.truncated {
                        rows.push(MenuRow::Separator);
                        rows.push(MenuRow::notice("Some workspace entries are not shown."));
                    }
                }
            }
            let max_width = (bounds.overlay_size.width - 32.0).max(1.0);
            let mut panel_width = MIN_WIDTH.min(max_width);
            if panel_width < max_width {
                for row in &rows {
                    panel_width = panel_width.max(row.intrinsic_width().min(max_width));
                    if panel_width >= max_width {
                        break;
                    }
                }
            }
            let below = bounds.anchor_rect.origin.y + bounds.anchor_rect.size.height + 4.0;
            let above = bounds.anchor_rect.origin.y - 4.0;
            let below_space = (bounds.overlay_size.height - below - 5.0).max(0.0);
            let above_space = (above - 5.0).max(0.0);
            let desired_height = rows.iter().map(MenuRow::extent).sum::<f32>() + PADDING_AND_BORDER;
            let place_below = desired_height <= below_space || below_space >= above_space;
            let height = desired_height.min(if place_below { below_space } else { above_space }).max(1.0);
            let top = if place_below { below } else { above - height }.max(5.0);
            let rows: Rc<[MenuRow]> = rows.into();
            let extents = rows.clone();
            let visible = rows.clone();
            let display = state.clone();
            let keys = state.clone();
            let list = ListView::builder(rows.len(), move |index| -> Widget {
                let visible = visible.clone();
                let display = display.clone();
                Builder::new(move |_| {
                    let active = display.active_row.get().or_else(|| {
                        display.entry_direction.get().and_then(|down| edge(&visible, down))
                    }) == Some(index);
                    visible[index].widget(active)
                }).into()
            }).item_extent_builder(move |index| extents[index].extent()).controller(state.viewport.clone());
            let content = Focus::new(list).node(state.keyboard.clone())
                .include_semantics(false).skip_traversal(true)
                .on_key_event(move |_, event| {
                    if !event.state.is_down() || event.is_composing {
                        return KeyEventResult::Ignored;
                    }
                    let active = keys.active_row.get().or_else(|| {
                        keys.entry_direction.get().and_then(|down| edge(&rows, down))
                    });
                    let index = match event.code {
                        Code::ArrowLeft if go_back.is_some() => {
                            if let Some(back) = &go_back { back(); }
                            keys.keyboard.request_focus();
                            return KeyEventResult::Handled;
                        }
                        Code::Escape => {
                            keys.anchor.close();
                            keys.trigger.request_focus();
                            return KeyEventResult::Handled;
                        }
                        Code::Home => edge(&rows, true),
                        Code::End => edge(&rows, false),
                        Code::ArrowDown => next(&rows, active, true),
                        Code::ArrowUp => next(&rows, active, false),
                        Code::Enter | Code::NumpadEnter | Code::Space => {
                            if let Some(action) = active.and_then(|i| rows.get(i)).and_then(MenuRow::action) {
                                action();
                            }
                            return KeyEventResult::Handled;
                        }
                        _ => return KeyEventResult::Ignored,
                    };
                    if let Some(index) = index {
                        keys.active_row.set(Some(index));
                        keys.keyboard.request_focus();
                        let top = rows.iter().take(index).map(MenuRow::extent).sum::<f32>();
                        let bottom = top + rows[index].extent();
                        let offset = keys.viewport.offset();
                        let extent = keys.viewport.viewport_extent();
                        if top < offset {
                            keys.viewport.jump_to(top);
                        } else if bottom > offset + extent {
                            keys.viewport.jump_to(bottom - extent);
                        }
                    }
                    KeyEventResult::Handled
                });
            let panel = Container::new().width(panel_width).height(height)
                .padding(EdgeInsets::all(4.0))
                .decoration(
                    BoxDecoration::new()
                        .color(crate::theme::rgba(255, 255, 255, 213))
                        .border(Border::new(1.0, crate::theme::rgba(24, 24, 27, 26)))
                        .border_radius(BorderRadius::circular(8.0)),
                )
                .child(content);
            use incular::rendering::{ColorFilter, ImageFilter};
            let glass = BackdropFilter::image_filter(ImageFilter::compose(
                ImageFilter::color(ColorFilter::saturation(1.14)), ImageFilter::blur(12.0, 12.0),
            ), panel).expect("supported reference popup effects");
            let panel = Container::new().width(panel_width).height(height)
                .decoration(BoxDecoration::new().border_radius(BorderRadius::circular(8.0))
                    .box_shadow([BoxShadow::new(Color::rgba(0,0,0,140),Offset::new(0.0,16.0),40.0,-18.0)]))
                .child(ClipRRect::new(8.0, glass));
            let x = bounds.anchor_rect.origin.x.clamp(5.0, (bounds.overlay_size.width-panel_width-5.0).max(5.0));
            let dismiss = close.clone();
            let panel = TapRegion::new(Semantics::new(SelectionContainer::disabled(panel))
                .container(true).role(SemanticRole::Menu))
                .group_id(bounds.tap_region_group_id.clone())
                .on_tap_outside(move |_| dismiss.close());
            Stack::new([Positioned::new(panel).left(x).top(top).width(panel_width)]).into()
        }).on_open(move || focus_on_open.request_focus()).child(trigger);
        Container::new()
            .margin(EdgeInsets::symmetric(2.0, 0.0))
            .child(panel)
            .into()
    }
}

fn name_or_project(path: &Path, project: &str) -> String {
    path.file_name()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_else(|| project.to_owned())
}

#[derive(Clone)]
enum MenuIcon {
    None,
    Back,
    Retry,
    Folder(PathBuf),
    File(PathBuf),
}

#[derive(Clone)]
enum MenuRow {
    Separator,
    Item {
        name: String,
        icon: MenuIcon,
        checked: Option<bool>,
        action: Option<Rc<dyn Fn()>>,
    },
}

impl MenuRow {
    fn item(name: impl Into<String>, icon: MenuIcon, action: Rc<dyn Fn()>) -> Self {
        Self::Item {
            name: name.into(),
            icon,
            checked: None,
            action: Some(action),
        }
    }

    fn file(name: String, path: PathBuf, selected: bool, action: Rc<dyn Fn()>) -> Self {
        Self::Item {
            name,
            icon: MenuIcon::File(path),
            checked: Some(selected),
            action: Some(action),
        }
    }

    fn notice(name: &str) -> Self {
        Self::Item {
            name: name.into(),
            icon: MenuIcon::None,
            checked: None,
            action: None,
        }
    }

    fn extent(&self) -> f32 {
        if matches!(self, Self::Separator) {
            SEPARATOR_HEIGHT
        } else {
            ROW_HEIGHT
        }
    }

    fn intrinsic_width(&self) -> f32 {
        let Self::Item { name, icon, .. } = self else {
            return 0.0;
        };
        let width = incular::text::TextPainter::compute_max_intrinsic_width(
            TextSpan::new(name).style(menu_text()),
            TextDirection::Ltr,
            0.0,
            f32::INFINITY,
        )
        .unwrap_or_default()
        .ceil();
        let graphic_lanes = match icon {
            MenuIcon::None => 0.0,
            MenuIcon::Folder(_) => 38.0,
            _ => 20.0,
        };
        width + graphic_lanes + 16.0 + PADDING_AND_BORDER
    }

    fn action(&self) -> Option<&Rc<dyn Fn()>> {
        match self {
            Self::Item { action, .. } => action.as_ref(),
            Self::Separator => None,
        }
    }

    fn widget(&self, active: bool) -> Widget {
        let Self::Item {
            name,
            icon: graphic,
            checked,
            action,
        } = self
        else {
            return Container::new()
                .height(1.0)
                .margin(EdgeInsets::symmetric(0.0, 4.0))
                .color(rule_color())
                .into();
        };
        let mut row = Vec::new();
        match graphic {
            MenuIcon::None => {}
            MenuIcon::Back => row.push(icon("arrow-left", 16.0, muted_color())),
            MenuIcon::Retry => row.push(icon("refresh-cw", 16.0, muted_color())),
            MenuIcon::Folder(_) => row.push(icon(
                "folder",
                16.0,
                crate::theme::rgba(
                    muted_color().red,
                    muted_color().green,
                    muted_color().blue,
                    204,
                ),
            )),
            MenuIcon::File(path) => row.push(file_tree_file(path, 16.0, muted_color())),
        }
        let label: Widget = Text::new(name.clone())
            .max_lines(Some(1))
            .overflow(TextOverflow::Ellipsis)
            .style(menu_text())
            .into();
        let label = match graphic {
            MenuIcon::Folder(path) | MenuIcon::File(path) => {
                path_tooltip(label, path.to_string_lossy().into_owned(), true)
            }
            _ => label,
        };
        row.push(Expanded::new(label).into());
        if matches!(graphic, MenuIcon::Folder(_)) {
            row.push(chevron());
        }
        // T3 applies a negative 2px horizontal margin to glyphs; the
        // measured first icon starts 6px inside an 8px padded item.
        let has_icon = !matches!(graphic, MenuIcon::None);
        let leading = if has_icon { 6.0 } else { 8.0 };
        let trailing = if matches!(graphic, MenuIcon::Folder(_)) {
            6.0
        } else {
            8.0
        };
        let button = Button::with_child(
            name,
            Row::new(row)
                .spacing(if has_icon { 6.0 } else { 8.0 })
                .cross_axis_alignment(CrossAxisAlignment::Center)
                .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .background(if active {
                    crate::theme::rgba(244, 244, 245, 255)
                } else if *checked == Some(true) {
                    crate::theme::rgba(24, 24, 27, 20)
                } else {
                    Color::TRANSPARENT
                })
                .height(ROW_HEIGHT)
                .padding(EdgeInsets::only(leading, 0.0, trailing, 0.0))
                .border_radius(4.0)
                .alignment(Alignment::CENTER_LEFT),
        );
        let enabled = action.is_some();
        let row = if let Some(invoke) = action.clone() {
            button.on_click(move || invoke())
        } else {
            button.enabled(false)
        };
        let focus = FocusNode::new();
        let semantic_focus = focus.clone();
        let mut semantics = Semantics::new(ExcludeSemantics::new(row))
            .container(true)
            .label(name)
            .role(if checked.is_some() {
                SemanticRole::MenuItemRadio
            } else {
                SemanticRole::MenuItem
            })
            .enabled(enabled)
            .focusable(enabled);
        if let Some(checked) = *checked {
            semantics = semantics.checked(checked).selected(checked);
        }
        if let Some(invoke) = action.clone() {
            let tap = invoke.clone();
            semantics = semantics
                .on_focus(move || semantic_focus.request_focus())
                .on_tap(move || tap());
            return Focus::new(semantics)
                .node(focus)
                .include_semantics(false)
                .on_key_event(move |_, event| {
                    if event.state.is_down()
                        && !event.is_composing
                        && matches!(event.code, Code::Enter | Code::NumpadEnter | Code::Space)
                    {
                        invoke();
                        return KeyEventResult::Handled;
                    }
                    KeyEventResult::Ignored
                })
                .into();
        }
        semantics.into()
    }
}

fn menu_text() -> TextStyle {
    crate::typography::interface()
        .font_size(14.0)
        .line_height_absolute(20.0)
        .color(crate::theme::rgba(24, 24, 27, 255))
}

fn edge(rows: &[MenuRow], forward: bool) -> Option<usize> {
    if forward {
        rows.iter().position(|row| row.action().is_some())
    } else {
        rows.iter().rposition(|row| row.action().is_some())
    }
}

fn next(rows: &[MenuRow], active: Option<usize>, forward: bool) -> Option<usize> {
    active
        .and_then(|index| {
            if forward {
                rows.iter()
                    .enumerate()
                    .skip(index + 1)
                    .find(|(_, row)| row.action().is_some())
                    .map(|(i, _)| i)
            } else {
                rows.get(..index)?
                    .iter()
                    .rposition(|row| row.action().is_some())
            }
        })
        .or_else(|| edge(rows, forward))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadcrumb_order_uses_natural_numbers_and_ignores_case_and_accent() {
        use std::cmp::Ordering;
        let locale = menu_collator(Some("en_IN.UTF-8"));
        assert_eq!(locale.compare("Episode 2", "Episode 10"), Ordering::Less);
        assert_eq!(locale.compare("Résumé.md", "resume.md"), Ordering::Equal);
        assert_eq!(locale.compare("章2.md", "章10.md"), Ordering::Less);
    }

    #[test]
    fn row_tooltip_prefers_right_and_flips_at_the_viewport_edge() {
        let anchor = Size::new(80.0, 24.0);
        let tooltip = Size::new(160.0, 20.0);
        let viewport = Size::new(840.0, 400.0);
        assert_eq!(
            path_tooltip_offset(
                Offset::new(100.0, 100.0),
                anchor,
                tooltip,
                viewport,
                40.0,
                true
            ),
            Offset::new(144.0, 90.0)
        );
        assert_eq!(
            path_tooltip_offset(
                Offset::new(800.0, 9.0),
                anchor,
                tooltip,
                viewport,
                40.0,
                true
            ),
            Offset::new(596.0, 45.0)
        );
    }

    #[test]
    fn crumb_tooltip_flips_below_the_native_caption_strip() {
        let anchor = Size::new(160.0, 16.0);
        let popup = Size::new(320.0, 43.0);
        let viewport = Size::new(1280.0, 800.0);
        assert_eq!(
            path_tooltip_offset(
                Offset::new(924.0, 54.0),
                anchor,
                popup,
                viewport,
                40.0,
                false
            ),
            Offset::new(764.0, 66.0)
        );
        assert_eq!(
            path_tooltip_offset(
                Offset::new(924.0, 130.0),
                anchor,
                popup,
                viewport,
                40.0,
                false
            ),
            Offset::new(764.0, 75.0)
        );
    }
}

pub(crate) fn path_tooltip(child: Widget, path_label: String, beside: bool) -> Widget {
    use incular::widgets::{RawTooltip, RawTooltipTriggerMode};
    let tooltip = RawTooltip::with_builder(child, move || {
        Container::new()
            .padding(EdgeInsets::symmetric(8.0, 4.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::white())
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(6.0))
                    .box_shadow([BoxShadow::new(
                        Color::rgba(0, 0, 0, 13),
                        Offset::new(0.0, 4.0),
                        6.0,
                        -1.0,
                    )]),
            )
            .child(ConstrainedBox::new(
                Constraints::new(0.0, 302.0, 0.0, f32::INFINITY),
                Text::new(&path_label).style(
                    crate::typography::interface()
                        .font_size(12.0)
                        .line_height_absolute(16.5)
                        .color(crate::theme::rgba(24, 24, 27, 255)),
                ),
            ))
            .into()
    })
    .trigger_mode(RawTooltipTriggerMode::Manual)
    .wait_duration(std::time::Duration::from_millis(600))
    .prefer_below(false)
    .vertical_offset(12.0)
    .ignore_pointer(true)
    .enable_tap_to_dismiss(false)
    .exclude_from_semantics(true);
    tooltip
        .position_delegate(move |context| {
            path_tooltip_offset(
                context.target,
                context.target_size,
                context.tooltip_size,
                context.overlay_size,
                if cfg!(target_os = "macos") {
                    52.0
                } else {
                    40.0
                },
                beside,
            )
        })
        .into()
}

fn path_tooltip_offset(
    target: Offset,
    anchor: Size,
    popup: Size,
    viewport: Size,
    titlebar: f32,
    beside: bool,
) -> Offset {
    // TooltipPopup uses a 4px distance and 5px edge clearance in addition
    // to the reference desktop caption strip. A top tooltip flips below
    // the crumb instead of covering the caption when it cannot fit above.
    let padding = 5.0;
    let gap = 4.0;
    let min_y = padding + titlebar;
    let max_x = (viewport.width - padding - popup.width).max(padding);
    let max_y = (viewport.height - padding - popup.height).max(min_y);
    let (x, y) = if beside {
        let right = target.x + anchor.width * 0.5 + gap;
        let left = target.x - anchor.width * 0.5 - gap - popup.width;
        (
            if right <= max_x { right } else { left },
            target.y - popup.height * 0.5,
        )
    } else {
        let above = target.y - anchor.height * 0.5 - gap - popup.height;
        let below = target.y + anchor.height * 0.5 + gap;
        let y = if above >= min_y || below > max_y && above - min_y >= max_y - below {
            above
        } else {
            below
        };
        (target.x - popup.width * 0.5, y)
    };
    Offset::new(x.clamp(padding, max_x), y.clamp(min_y, max_y))
}
