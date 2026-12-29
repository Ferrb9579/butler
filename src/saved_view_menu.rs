//! The menu that saves a search of a list under a name and brings it back.
//! Pinned T3 SavedViewsMenu.tsx.

use crate::{
    empty_workspace::{ink_color, muted_color},
    popover,
    preferences::Preferences,
    pull_requests_page::{field, ghost, say, square},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    saved_views::{self, SavedView},
    settings::Settings,
};
use incular::{prelude::*, widgets::MenuController};
use std::rc::Rc;

const WIDTH: f32 = 260.0;

type Read<F> = fn(&Settings) -> &Vec<SavedView<F>>;
type Show<F> = Rc<dyn Fn(&SavedView<F>)>;
type Kept<F> = fn(&mut Settings) -> &mut Vec<SavedView<F>>;

#[derive(Clone)]
pub struct SavedViewMenu<F> {
    preferences: Preferences,
    menu: MenuController,
    name: TextEditingController,
    label: &'static str,
    read: Read<F>,
    kept: Kept<F>,
}

impl<F: Copy + PartialEq + 'static> SavedViewMenu<F> {
    pub fn new(
        preferences: Preferences,
        label: &'static str,
        read: Read<F>,
        kept: Kept<F>,
    ) -> Self {
        Self {
            preferences,
            menu: MenuController::new(),
            name: TextEditingController::new(),
            label,
            read,
            kept,
        }
    }

    fn save(&self, mut view: SavedView<F>) {
        view.name = self.name.text();
        let mut saved = false;
        self.preferences.update(|settings| {
            saved = saved_views::save((self.kept)(settings), view);
        });
        if saved {
            self.name.clear();
            self.menu.close();
        }
    }

    /// `show` puts a saved search back on the page.
    pub fn view(&self, search: &str, filters: F, show: Show<F>) -> Widget {
        let saved = (self.read)(&self.preferences.get()).clone();
        let current = SavedView {
            name: String::new(),
            search: search.trim().to_owned(),
            filters,
        };
        let chosen = saved
            .iter()
            .find(|view| (&view.search, view.filters) == (&current.search, current.filters));
        let label = chosen.map_or("Views", |view| view.name.as_str());
        let anchor = Button::with_child(
            format!("{} {label}", self.label),
            Row::new([
                icon("bookmark", 16.0, muted_color()),
                Container::new()
                    .constraints(Constraints::new(0.0, 120.0, 0.0, 20.0))
                    .child(say(label, 14.0, FontWeight::W400, ink_color()))
                    .into(),
                icon("chevron-down", 12.0, muted_color()),
            ])
            .spacing(6.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Outline)
                .height(32.0)
                .padding(EdgeInsets::symmetric(10.0, 0.0)),
        )
        .on_click(popover::toggle(&self.menu));
        #[expect(clippy::cast_precision_loss, reason = "a menu has few rows")]
        let height = (32.0 * saved.len() as f32).min(256.0) + 48.0;
        let chosen = chosen.map(|view| view.name.clone());
        let menu = self.clone();
        popover::panel(
            &self.menu,
            Size::new(WIDTH, height),
            anchor.into(),
            move || {
                let rows = saved.iter().map(|view| {
                    let mark = if chosen.as_ref() == Some(&view.name) {
                        "check"
                    } else {
                        "bookmark"
                    };
                    let (own, show) = (menu.clone(), show.clone());
                    let (shown, name) = (view.clone(), view.name.clone());
                    Row::new([
                        Expanded::new(
                            Button::with_child(
                                format!("Show view: {}", view.name),
                                Row::new([
                                    icon(mark, 14.0, muted_color()),
                                    Expanded::new(say(
                                        &view.name,
                                        14.0,
                                        FontWeight::W400,
                                        ink_color(),
                                    ))
                                    .into(),
                                ])
                                .spacing(8.0)
                                .cross_axis_alignment(CrossAxisAlignment::Center)
                                .into(),
                            )
                            .style(
                                ButtonStyle::new()
                                    .variant(ButtonVariant::Ghost)
                                    .background(Color::TRANSPARENT)
                                    .height(32.0)
                                    .padding(EdgeInsets::symmetric(8.0, 0.0)),
                            )
                            .on_click(move || {
                                own.menu.close();
                                show(&shown);
                            }),
                        )
                        .into(),
                        ghost(&format!("Delete view: {}", view.name), "x", {
                            let menu = menu.clone();
                            move || {
                                menu.preferences.update(|settings| {
                                    (menu.kept)(settings).retain(|view| view.name != name);
                                });
                            }
                        }),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into()
                });
                let list = Column::new(rows.collect::<Vec<Widget>>())
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch);
                let (save, current) = (menu.clone(), current.clone());
                let entry = Row::new([
                    Widget::from(Expanded::new(field(
                        &menu.name,
                        "View name",
                        "Save this search as",
                        32.0,
                        None,
                    ))),
                    square("Save view", "plus", move || save.save(current.clone())),
                ])
                .spacing(8.0);
                Container::new()
                    .padding(EdgeInsets::all(4.0))
                    .child(
                        Column::new([
                            Widget::from(Expanded::new(SingleChildScrollView::new(list))),
                            Container::new()
                                .padding(EdgeInsets::all(4.0))
                                .child(entry)
                                .into(),
                        ])
                        .cross_axis_alignment(CrossAxisAlignment::Stretch),
                    )
                    .into()
            },
        )
    }
}
