//! What the agent waits for, in the place of the message box.

use crate::{
    conversation::Ask,
    look::{Look, stack, wide},
    phone::{Chat, Phone, Picks},
};
use butler_agent::{ApprovalKind, Question, UserQuestions};
use butler_protocol::{Approval, Decision};
use incular::{
    material::{
        FilledButton, Icons, InkWell, InputDecoration, OutlinedButton, TextButton, TextField,
    },
    prelude::*,
    widgets::{MergeSemantics, Semantics},
};

pub fn panel(
    look: &Look,
    phone: &Phone,
    chat: Chat,
    ask: &Ask,
    count: usize,
    height: f32,
) -> Widget {
    let (body, buttons) = match ask {
        Ask::Approval(approval) => approve(look, phone, chat, approval, count),
        Ask::Questions(questions) => answer(look, phone, chat, questions),
    };
    // Long commands scroll; the buttons always stay in reach.
    let body = ConstrainedBox::new(
        Constraints::new(0.0, f32::INFINITY, 0.0, (height - 120.0).max(80.0)),
        ListView::new([body]).shrink_wrap(true),
    );
    let content = Container::new()
        .padding(EdgeInsets::only(16.0, 16.0, 16.0, 12.0))
        .decoration(
            BoxDecoration::new()
                .color(look.colors.surface_container)
                .border(Border::new(1.0, look.colors.outline_variant))
                .border_radius(BorderRadius::circular(24.0)),
        )
        .child(stack([body.into(), buttons], 14.0));
    SafeArea::new(Padding::new(
        EdgeInsets::only(10.0, 6.0, 10.0, 10.0),
        content,
    ))
    .top(false)
    .into()
}

fn heading(look: &Look, icon: incular::material::MaterialIcon, words: String) -> Widget {
    Row::new([
        look.icon(icon, 20.0, look.amber()),
        Widget::from(Expanded::new(look.strong(words))),
    ])
    .spacing(10.0)
    .cross_axis_alignment(CrossAxisAlignment::Center)
    .into()
}

fn approve(
    look: &Look,
    phone: &Phone,
    chat: Chat,
    approval: &Approval,
    count: usize,
) -> (Widget, Widget) {
    let (icon, words) = match approval.kind {
        ApprovalKind::Command => (Icons::TERMINAL, "Run this command?"),
        ApprovalKind::FileChange => (Icons::EDIT, "Change this file?"),
        ApprovalKind::FileRead => (Icons::DESCRIPTION, "Read this file?"),
        ApprovalKind::Permission => (Icons::BUILD, "Use this tool?"),
    };
    let words = if count > 1 {
        format!("{words}  1 of {count}")
    } else {
        words.to_owned()
    };
    let mut rows = vec![heading(look, icon, words)];
    let detail = approval.detail.trim();
    if !detail.is_empty() {
        rows.push(
            Container::new()
                .padding(EdgeInsets::all(12.0))
                .decoration(
                    BoxDecoration::new()
                        .color(look.colors.surface_container_lowest)
                        .border_radius(BorderRadius::circular(12.0)),
                )
                .child(Text::new(detail).style(look.mono(14.0)))
                .into(),
        );
    }
    if let Some(reason) = &approval.reason {
        rows.push(look.muted(reason).into());
    }
    phone.saw(&approval.request);
    let act = |decision: Decision| {
        let (phone, request) = (phone.clone(), approval.request.clone());
        move || {
            // The panel comes up where the message box was. A tap that was
            // meant for the box must not let the agent do something.
            if phone.has_settled(&request) {
                phone.decide(chat, request.clone(), decision);
            }
        }
    };
    let tall = |button: Widget| -> Widget {
        Expanded::new(SizedBox::new().height(48.0).child(button)).into()
    };
    let buttons = stack(
        [
            Row::new([
                tall(
                    OutlinedButton::with_child(wide("Decline"))
                        .on_click(act(Decision::Decline))
                        .into(),
                ),
                tall(
                    FilledButton::with_child(wide("Approve"))
                        .on_click(act(Decision::Approve))
                        .into(),
                ),
            ])
            .spacing(10.0)
            .into(),
            Row::new([
                Expanded::new(
                    TextButton::new("Always in this chat")
                        .on_click(act(Decision::ApproveForSession)),
                )
                .into(),
                Widget::from(Expanded::new(
                    TextButton::new("Stop the agent").on_click(act(Decision::Cancel)),
                )),
            ])
            .into(),
        ],
        4.0,
    );
    (stack(rows, 12.0), buttons)
}

/// The answer as it stands: what was picked and, last, what was typed.
fn given(picks: &Picks, question: &Question, typed: &str) -> Vec<String> {
    let typed = typed.trim();
    let mut answer = picks.chosen.get(&question.id).cloned().unwrap_or_default();
    if !typed.is_empty() {
        if !question.multiple {
            answer.clear();
        }
        answer.push(typed.to_owned());
    }
    answer
}

fn answer(look: &Look, phone: &Phone, chat: Chat, asked: &UserQuestions) -> (Widget, Widget) {
    let (signal, typed) = phone.picks(&asked.request);
    let picks = signal.get();
    let Some(question) = asked.questions.get(picks.question) else {
        return (SizedBox::shrink().into(), SizedBox::shrink().into());
    };
    let (count, last) = (
        asked.questions.len(),
        picks.question + 1 == asked.questions.len(),
    );
    let head = if count > 1 {
        format!("{}  {} of {count}", question.header, picks.question + 1)
    } else {
        question.header.clone()
    };
    let mut rows = vec![
        heading(look, Icons::HELP_OUTLINE, head),
        look.text(&question.text).into(),
    ];
    let chosen = picks.chosen.get(&question.id);
    for option in &question.options {
        let on = chosen.is_some_and(|chosen| chosen.contains(&option.label));
        let icon = match (question.multiple, on) {
            (true, true) => Icons::CHECK_BOX,
            (true, false) => Icons::CHECK_BOX_OUTLINE_BLANK,
            (false, true) => Icons::RADIO_BUTTON_CHECKED,
            (false, false) => Icons::RADIO_BUTTON_UNCHECKED,
        };
        let color = if on {
            look.colors.primary
        } else {
            look.colors.on_surface_variant
        };
        let mut words: Vec<Widget> = vec![look.strong(&option.label).into()];
        if !option.description.is_empty() {
            words.push(look.muted(&option.description).into());
        }
        let spoken = format!("{}. {}", option.label, option.description);
        let (signal, id, label) = (signal.clone(), question.id.clone(), option.label.clone());
        let multiple = question.multiple;
        let row = InkWell::new(Padding::new(
            EdgeInsets::symmetric(4.0, 8.0),
            Row::new([
                look.icon(icon, 22.0, color),
                Widget::from(Expanded::new(stack(words, 0.0))),
            ])
            .spacing(12.0)
            .cross_axis_alignment(CrossAxisAlignment::Center),
        ))
        .border_radius(BorderRadius::circular(12.0))
        .on_tap(move || {
            signal.update(|picks| {
                let chosen = picks.chosen.entry(id.clone()).or_default();
                let on = chosen.contains(&label);
                if multiple && on {
                    chosen.retain(|other| *other != label);
                } else {
                    if !multiple {
                        chosen.clear();
                    }
                    chosen.push(label.clone());
                }
            });
        });
        rows.push(
            MergeSemantics::new(
                Semantics::new(row)
                    .label(spoken)
                    .checked(on)
                    .in_mutually_exclusive_group(!multiple),
            )
            .into(),
        );
    }
    rows.push(
        TextField::new(typed.text.clone())
            .input_decoration(InputDecoration::new().hint_text("Or type your own answer"))
            .semantic_label("Your own answer")
            .into(),
    );
    let stopping = phone.clone();
    let (phone, asked, question) = (phone.clone(), asked.clone(), question.clone());
    let button = Builder::new(move |_| {
        let ready = !given(&signal.get(), &question, &typed.read()).is_empty();
        let (phone, signal, text) = (phone.clone(), signal.clone(), typed.text.clone());
        let (asked, question) = (asked.clone(), question.clone());
        let next = move || {
            let mut picks = signal.get_untracked();
            let answer = given(&picks, &question, &text.text());
            if answer.is_empty() {
                return;
            }
            picks.chosen.insert(question.id.clone(), answer);
            text.clear();
            if last {
                phone.answer(chat, asked.request.clone(), picks.chosen);
            } else {
                picks.question += 1;
                signal.set(picks);
            }
        };
        SizedBox::new()
            .height(48.0)
            .child(
                FilledButton::with_child(wide(if last { "Answer" } else { "Next" }))
                    .enabled(ready)
                    .on_click(next),
            )
            .into()
    });
    let stop = TextButton::new("Stop the agent").on_click(move || stopping.stop(chat));
    (
        stack(rows, 10.0),
        stack([button.into(), Widget::from(stop)], 4.0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_answer_replaces_a_pick_but_joins_several() {
        let question = |multiple| Question {
            id: "q".into(),
            header: String::new(),
            text: String::new(),
            options: vec![],
            multiple,
        };
        let picks = Picks {
            question: 0,
            chosen: [("q".to_owned(), vec!["Red".to_owned()])].into(),
        };
        assert_eq!(given(&picks, &question(false), " "), ["Red"]);
        assert_eq!(given(&picks, &question(false), " Blue "), ["Blue"]);
        assert_eq!(given(&picks, &question(true), "Blue"), ["Red", "Blue"]);
        assert!(given(&Picks::default(), &question(true), "").is_empty());
    }
}
