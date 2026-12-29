//! Searches of the list that were saved under a name. Pinned T3
//! SavedViewsMenu.tsx and pullRequestSavedViews.ts.

use super::*;
use butler::pull_requests::SavedView;

const NAME_LIMIT: usize = 80;
const MENU: f32 = 260.0;

impl PullRequests {
    fn current_view(&self, name: String) -> SavedView {
        SavedView {
            name,
            search: self.0.search.text().trim().to_owned(),
            shown: self.0.shown.get(),
            sort: self.0.sort.get(),
        }
    }

    /// A view with a name that is taken changes the one that has it.
    fn save_view(&self) {
        let name = self.0.view_name.text().trim().to_owned();
        if name.is_empty() || name.chars().count() > NAME_LIMIT {
            return;
        }
        let view = self.current_view(name);
        self.0.view_name.clear();
        self.0.views_menu.close();
        self.0.preferences.update(|settings| {
            let views = &mut settings.pull_request_views;
            match views.iter_mut().find(|old| old.name == view.name) {
                Some(old) => *old = view,
                None => views.push(view),
            }
        });
    }

    fn show_view(&self, view: &SavedView) {
        self.0.search.set_text(view.search.clone());
        self.0.typed.set(view.search.clone());
        self.0.shown.set(view.shown);
        self.0.sort.set(view.sort);
        self.0.views_menu.close();
    }

    pub(super) fn views(&self) -> Widget {
        self.0.typed.get();
        let saved = self.0.preferences.get().pull_request_views.clone();
        let current = self.current_view(String::new());
        let fits = |view: &SavedView| {
            (&view.search, view.shown, view.sort) == (&current.search, current.shown, current.sort)
        };
        let chosen = saved.iter().find(|view| fits(view));
        let label = chosen.map_or("Views", |view| view.name.as_str());
        let anchor = Button::with_child(
            format!("Saved pull request views: {label}"),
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
        .on_click(popover::toggle(&self.0.views_menu));
        #[expect(clippy::cast_precision_loss, reason = "a menu has few rows")]
        let height = (32.0 * saved.len() as f32).min(256.0) + 48.0;
        let chosen = chosen.map(|view| view.name.clone());
        let page = self.clone();
        popover::panel(
            &self.0.views_menu,
            Size::new(MENU, height),
            anchor.into(),
            move || {
                let rows = saved.iter().map(|view| {
                    let mark = if chosen.as_ref() == Some(&view.name) {
                        "check"
                    } else {
                        "bookmark"
                    };
                    let (show, remove) = (page.clone(), page.clone());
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
                                plain()
                                    .height(32.0)
                                    .padding(EdgeInsets::symmetric(8.0, 0.0)),
                            )
                            .on_click(move || show.show_view(&shown)),
                        )
                        .into(),
                        ghost(&format!("Delete view: {}", view.name), "x", move || {
                            remove.0.preferences.update(|settings| {
                                settings.pull_request_views.retain(|view| view.name != name);
                            });
                        }),
                    ])
                    .cross_axis_alignment(CrossAxisAlignment::Center)
                    .into()
                });
                let list = Column::new(rows.collect::<Vec<Widget>>())
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch);
                let save = page.clone();
                let entry = Row::new([
                    Widget::from(Expanded::new(field(
                        &page.0.view_name,
                        "View name",
                        "Save this search as",
                        32.0,
                        None,
                    ))),
                    square("Save view", "plus", move || save.save_view()),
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
