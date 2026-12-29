//! The Code tab: changed files with their lines and the conversations on
//! them. Pinned T3 PullRequestCodeTab.tsx and PullRequestReviewAnnotation.tsx.

use super::{
    Chosen, PullRequests, counts, field, plain, problem_line, prose, row_of, rule_color, say, small,
};
use crate::{
    chat_markdown_view,
    diff_panel_view::{DiffPalette, PreparedMarks, stacked_rows},
    empty_workspace::{ink_color, muted_color},
    settings_icons::icon,
    ui::{Button, ButtonStyle, ButtonVariant},
};
use butler::{
    pull_requests::{Act, ChangedFile, Changes, Detail, Reply, Spot, Thread},
    review_patch::parse_file_patch,
};
use incular::{
    prelude::*,
    widgets::{GestureDetector, internal::ExplicitSemantics},
};
use std::path::Path;

/// More than this in one file is left to GitHub's own page.
const LONGEST_FILE: usize = 3_000;

/// Where the open comment field stands.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Writing {
    New(Spot),
    /// By the thread's first line of text and place in the list.
    Answer(usize),
}

pub(super) struct Code<'a> {
    pub chosen: &'a Chosen,
    pub detail: &'a Detail,
    pub changes: Option<&'a Result<Changes, String>>,
    pub threads: Option<&'a Result<Vec<Thread>, String>>,
    pub markdown: &'a chat_markdown_view::Page<'a>,
}

impl PullRequests {
    pub(super) fn code(&self, code: &Code<'_>) -> Vec<Widget> {
        let files = &code.detail.files;
        let opened = self.0.opened.get();
        let (all, page) = (opened.len() == files.len(), self.clone());
        let paths = files.iter().map(|file| file.path.clone());
        let every = paths.collect::<std::collections::BTreeSet<_>>();
        let mut parts = vec![
            SizedBox::new().height(12.0).into(),
            row_of(vec![
                Button::new(if all {
                    "Collapse all files"
                } else {
                    "Expand all files"
                })
                .style(plain())
                .on_click(move || {
                    page.0.opened.set(if all {
                        Default::default()
                    } else {
                        every.clone()
                    });
                })
                .into(),
            ]),
            SizedBox::new().height(8.0).into(),
        ];
        if let Some(Err(problem)) = code.threads {
            parts.push(problem_line(&format!(
                "Conversations unavailable: {problem}"
            )));
        }
        for file in files {
            let open = opened.contains(&file.path);
            parts.push(self.file_row(file, open));
            if open {
                parts.push(self.lines(&file.path, code));
            }
        }
        parts
    }

    fn file_row(&self, file: &ChangedFile, open: bool) -> Widget {
        let (page, path) = (self.clone(), file.path.clone());
        Button::with_child(
            format!("{} {path}", if open { "Collapse" } else { "Expand" }),
            Row::new([
                icon(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    14.0,
                    muted_color(),
                ),
                crate::settings_icons::file_tree_file(Path::new(&file.path), 16.0, muted_color()),
                Expanded::new(say(&file.path, 13.0, FontWeight::W400, ink_color())).into(),
                counts(file.additions, file.deletions),
            ])
            .spacing(8.0)
            .cross_axis_alignment(CrossAxisAlignment::Center)
            .into(),
        )
        .style(
            ButtonStyle::new()
                .variant(ButtonVariant::Ghost)
                .height(28.0)
                .padding(EdgeInsets::ZERO),
        )
        .on_click(move || {
            page.0.opened.update(|opened| {
                if !opened.remove(&path) {
                    opened.insert(path.clone());
                }
            });
        })
        .into()
    }

    fn lines(&self, path: &str, code: &Code<'_>) -> Widget {
        let patch = match code.changes {
            None => return prose("Loading changes…"),
            Some(Err(problem)) => return problem_line(problem),
            Some(Ok(changes)) => changes.file(path),
        };
        let Some((raw, patch)) =
            patch.and_then(|raw| Some((raw, parse_file_patch(raw.as_bytes()).ok()?)))
        else {
            return prose("GitHub gave no readable lines for this file.");
        };
        if patch.binary {
            return prose("This is a binary file.");
        }
        let lines = patch
            .hunks
            .iter()
            .map(|hunk| hunk.lines.len())
            .sum::<usize>();
        if lines == 0 {
            return prose("Only the file's name or mode changed.");
        }
        if lines > LONGEST_FILE {
            return prose("This file has too many changed lines to show here.");
        }
        let threads = code.threads.and_then(|threads| threads.as_ref().ok());
        let mut threads = threads
            .into_iter()
            .flatten()
            .enumerate()
            .filter(|(_, thread)| thread.path == path)
            .collect::<Vec<_>>();
        let ends = patch
            .hunks
            .iter()
            .map(|hunk| (hunk.old_start + hunk.old_count).max(hunk.new_start + hunk.new_count));
        let digits = ends.max().unwrap_or(1).max(1).ilog10() + 1;
        let marks = self.marks(code.chosen, path, raw);
        let writing = self.0.writing.get();
        let open = code.detail.summary.state == butler::pull_requests::State::Open;
        let mut rows = Vec::new();
        for (index, hunk) in patch.hunks.iter().enumerate() {
            rows.push(
                Container::new()
                    .padding(EdgeInsets::symmetric(8.0, 4.0))
                    .child(small(&format!(
                        "Line {}  {}",
                        hunk.new_start,
                        String::from_utf8_lossy(hunk.heading).trim()
                    )))
                    .into(),
            );
            let painted = stacked_rows(hunk, index, digits, DiffPalette::current(), &marks);
            for (line, row) in hunk.lines.iter().zip(painted) {
                let Some(number) = line.new.or(line.old) else {
                    rows.push(row);
                    continue;
                };
                let spot = Spot {
                    path: path.to_owned(),
                    line: number,
                    before: line.new.is_none(),
                };
                rows.push(if open {
                    self.pressable(row, &spot, line.text)
                } else {
                    row
                });
                threads.retain(|(place, thread)| {
                    // A context line has a number on both sides.
                    let here = thread.spot.as_ref() == Some(&spot)
                        || thread.spot.as_ref().is_some_and(|at| {
                            at.before && line.new.is_some() && line.old == Some(at.line)
                        });
                    if here {
                        rows.push(self.thread(*place, thread, code));
                    }
                    !here
                });
                if writing == Some(Writing::New(spot.clone())) {
                    let commit = code.detail.commit().to_owned();
                    rows.push(self.form(code.chosen, "Comment", move |body| Act::Note {
                        at: spot.clone(),
                        commit: commit.clone(),
                        body,
                    }));
                }
            }
        }
        if !threads.is_empty() {
            rows.push(
                Container::new()
                    .padding(EdgeInsets::symmetric(8.0, 4.0))
                    .child(small("Conversations not on the current diff"))
                    .into(),
            );
            rows.extend(
                threads
                    .into_iter()
                    .map(|(place, thread)| self.thread(place, thread, code)),
            );
        }
        Container::new()
            .margin(EdgeInsets::only(0.0, 2.0, 0.0, 8.0))
            .decoration(
                BoxDecoration::new()
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Column::new(rows)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    }

    /// Reading a file's code for its colors is done once for each patch.
    fn marks(&self, chosen: &Chosen, path: &str, raw: &str) -> std::rc::Rc<PreparedMarks> {
        let key = (
            chosen.clone(),
            path.to_owned(),
            raw.len(),
            self.0.revision.get(),
        );
        let mut kept = self.0.marks.borrow_mut();
        if kept.len() > 64 {
            kept.clear();
        }
        kept.entry(key)
            .or_insert_with(|| {
                std::rc::Rc::new(PreparedMarks::from_patch(raw.as_bytes(), Path::new(path)))
            })
            .clone()
    }

    fn pressable(&self, row: Widget, spot: &Spot, text: &[u8]) -> Widget {
        let label = format!(
            "Comment on {}line {}: {}",
            if spot.before { "removed " } else { "" },
            spot.line,
            String::from_utf8_lossy(text).trim()
        );
        let (page, at) = (self.clone(), spot.clone());
        let write = move || page.write(Some(Writing::New(at.clone())));
        let row = incular::widgets::ExcludeSemantics::new(row);
        Widget::from(GestureDetector::new(row).on_tap(write)).semantics(
            ExplicitSemantics::new(SemanticRole::Button)
                .label(label)
                .actions([SemanticActionKind::Activate]),
        )
    }

    pub(super) fn write(&self, writing: Option<Writing>) {
        if self.0.writing.get() != writing {
            self.0.note.clear();
            self.0.writing.set(writing);
        }
    }

    fn form(&self, chosen: &Chosen, send: &str, make: impl Fn(String) -> Act + 'static) -> Widget {
        let idle = !self.0.busy.get();
        let (page, chosen, cancel) = (self.clone(), chosen.clone(), self.clone());
        self.boxed(vec![
            field(&self.0.note, "Line comment", "Leave a comment", 76.0, None),
            SizedBox::new().height(8.0).into(),
            row_of(vec![
                Button::new(send)
                    .style(plain())
                    .enabled(idle)
                    .on_click(move || {
                        let text = page.0.note.text().trim().to_owned();
                        if !text.is_empty() {
                            page.act(&chosen, make(text));
                        }
                    })
                    .into(),
                Button::new("Discard this comment")
                    .style(plain())
                    .on_click(move || cancel.write(None))
                    .into(),
            ]),
        ])
    }

    fn boxed(&self, parts: Vec<Widget>) -> Widget {
        Container::new()
            .padding(EdgeInsets::all(12.0))
            .margin(EdgeInsets::all(8.0))
            .decoration(
                BoxDecoration::new()
                    .color(crate::theme::white())
                    .border(Border::new(1.0, rule_color()))
                    .border_radius(BorderRadius::circular(8.0)),
            )
            .child(
                Column::new(parts)
                    .main_axis_size(MainAxisSize::Min)
                    .cross_axis_alignment(CrossAxisAlignment::Stretch),
            )
            .into()
    }

    fn thread(&self, place: usize, thread: &Thread, code: &Code<'_>) -> Widget {
        let shown = !thread.resolved || self.0.unfolded.get().contains(&place);
        let mut parts = Vec::new();
        if thread.resolved {
            let page = self.clone();
            let count = thread.replies.len();
            parts.push(row_of(vec![
                Button::new(if shown {
                    "Hide resolved conversation".to_owned()
                } else {
                    format!(
                        "Resolved, {count} {}",
                        if count == 1 { "comment" } else { "comments" }
                    )
                })
                .style(plain())
                .on_click(move || {
                    page.0.unfolded.update(|open| {
                        if !open.remove(&place) {
                            open.insert(place);
                        }
                    });
                })
                .into(),
            ]));
        }
        if shown {
            for reply in &thread.replies {
                parts.push(note(reply, code.markdown));
            }
            if self.0.writing.get() == Some(Writing::Answer(place)) {
                let to = thread.clone();
                parts.push(self.form(code.chosen, "Reply", move |body| Act::Answer {
                    thread: to.clone(),
                    body,
                }));
            } else {
                let (answer, page) = (self.clone(), self.clone());
                let (chosen, of) = (code.chosen.clone(), thread.clone());
                parts.push(row_of(vec![
                    Button::new("Reply")
                        .style(plain())
                        .on_click(move || answer.write(Some(Writing::Answer(place))))
                        .into(),
                    Button::new(if thread.resolved {
                        "Unresolve"
                    } else {
                        "Resolve"
                    })
                    .style(plain())
                    .enabled(!self.0.busy.get())
                    .on_click(move || {
                        page.act(
                            &chosen,
                            Act::Resolve {
                                resolved: !of.resolved,
                                thread: of.clone(),
                            },
                        );
                    })
                    .into(),
                ]));
            }
        }
        self.boxed(parts)
    }
}

fn note(reply: &Reply, markdown: &chat_markdown_view::Page<'_>) -> Widget {
    let mut line = vec![Widget::from(Expanded::new(say(
        &reply.author,
        12.0,
        FontWeight::W500,
        ink_color(),
    )))];
    line.extend(super::since(&reply.at).map(|since| small(&since)));
    Container::new()
        .margin(EdgeInsets::only(0.0, 0.0, 0.0, 8.0))
        .child(
            Column::new([
                Widget::from(Row::new(line).spacing(6.0)),
                chat_markdown_view::view(&reply.body, false, markdown),
            ])
            .spacing(4.0)
            .main_axis_size(MainAxisSize::Min)
            .cross_axis_alignment(CrossAxisAlignment::Stretch),
        )
        .into()
}
