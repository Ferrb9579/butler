//! Shortcut commands that act on threads and on the model picker, by the
//! names that T3 Code's keybindings use.

use crate::trail::Direction;
use butler::usage::{Metric, Period};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Next,
    Previous,
}

impl Step {
    /// The item one step from `current`; the ends stop. With nothing chosen,
    /// it starts at the near end.
    pub fn from<T: PartialEq + Copy>(self, items: &[T], current: Option<T>) -> Option<T> {
        let Some(current) = current else {
            return match self {
                Self::Next => items.first(),
                Self::Previous => items.last(),
            }
            .copied();
        };
        let at = items.iter().position(|item| *item == current)?;
        match self {
            Self::Next => items.get(at + 1),
            Self::Previous => items.get(at.checked_sub(1)?),
        }
        .copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Visit(Direction),
    /// Counted from zero, in the order shown.
    Jump(usize),
    Thread(Step),
    Pin,
    Settle,
    Stop,
    Mode,
    Effort(Step),
    Models,
    Model(usize),
    Provider(Step),
    Appearance,
    /// Sets the message aside, or brings one back.
    Stash,
    /// Opens the menu that says where a new thread works.
    Place,
    Branch,
    PreviousTree,
    /// Moves the keyboard between the parts of the window.
    Area(Step),
    /// Opens the project in the editor picked last.
    Favorite,
    EditQueued,
    SteerQueued,
    /// Sends with the other follow-up behavior.
    SendOther,
    /// Sends, and leaves an empty new thread on screen.
    SendAndNew,
    Retitle,
    AddPanel,
    Reopen,
    CopyReference,
    CopyNumber,
    Themes,
    Usage,
    UsageMetric(Metric),
    UsagePeriod(Period),
}

impl Command {
    pub fn named(name: &str) -> Option<Self> {
        let numbered = |prefix| {
            name.strip_prefix(prefix)
                .and_then(|number| number.parse::<usize>().ok())
                .and_then(|number| number.checked_sub(1))
        };
        if let Some(index) = numbered("thread.jump.") {
            return Some(Self::Jump(index));
        }
        if let Some(index) = numbered("modelPicker.jump.") {
            return Some(Self::Model(index));
        }
        Some(match name {
            "navigation.back" => Self::Visit(Direction::Back),
            "navigation.forward" => Self::Visit(Direction::Forward),
            "thread.next" => Self::Thread(Step::Next),
            "thread.previous" => Self::Thread(Step::Previous),
            "thread.pin" => Self::Pin,
            "thread.settle" => Self::Settle,
            "thread.stop" => Self::Stop,
            "composer.mode" => Self::Mode,
            "composer.increaseEffort" => Self::Effort(Step::Next),
            "composer.decreaseEffort" => Self::Effort(Step::Previous),
            // Effort is chosen in the same popup.
            "modelPicker.toggle" | "composer.effort" => Self::Models,
            "modelPicker.nextProvider" => Self::Provider(Step::Next),
            "modelPicker.previousProvider" => Self::Provider(Step::Previous),
            "appearance.cycle" => Self::Appearance,
            "composer.stash" => Self::Stash,
            "composer.workspace" => Self::Place,
            "composer.branch" => Self::Branch,
            "workspace.focusNext" => Self::Area(Step::Next),
            "workspace.focusPrevious" => Self::Area(Step::Previous),
            "composer.previousWorktree" => Self::PreviousTree,
            "composer.sendAlternate" => Self::SendOther,
            "composer.sendBackground" | "composer.sendAndNewThread" => Self::SendAndNew,
            "editor.openFavorite" => Self::Favorite,
            "thread.editQueuedMessage" => Self::EditQueued,
            "thread.steerQueuedMessage" => Self::SteerQueued,
            "thread.regenerateTitle" => Self::Retitle,
            "rightPanel.new" => Self::AddPanel,
            "view.reopenClosed" => Self::Reopen,
            "thread.copyReference" => Self::CopyReference,
            "pullRequest.copyNumber" => Self::CopyNumber,
            "theme.select" => Self::Themes,
            "usage.open" => Self::Usage,
            "usage.cost" => Self::UsageMetric(Metric::Cost),
            "usage.tokens" => Self::UsageMetric(Metric::Tokens),
            "usage.limits" => Self::UsageMetric(Metric::Limits),
            "usage.period.day" => Self::UsagePeriod(Period::Day),
            "usage.period.week" => Self::UsagePeriod(Period::Week),
            "usage.period.month" => Self::UsagePeriod(Period::Month),
            "usage.period.quarter" => Self::UsagePeriod(Period::Quarter),
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_count_from_one_and_steps_stop_at_the_ends() {
        assert_eq!(Command::named("thread.jump.1"), Some(Command::Jump(0)));
        assert_eq!(
            Command::named("modelPicker.jump.9"),
            Some(Command::Model(8))
        );
        assert_eq!(Command::named("thread.jump.0"), None);
        assert_eq!(Command::named("composer.dictation"), None);
        let items = [1, 2, 3];
        assert_eq!(Step::Next.from(&items, Some(1)), Some(2));
        assert_eq!(Step::Next.from(&items, Some(3)), None);
        assert_eq!(Step::Previous.from(&items, Some(1)), None);
        assert_eq!(Step::Previous.from(&items, None), Some(3));
        assert_eq!(Step::Next.from(&items, Some(9)), None);
    }
}
