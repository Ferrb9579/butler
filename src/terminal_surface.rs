//! Session identity and split state for T3's right-panel terminal.
//! This model does not launch processes or expose an unfinished surface.
use std::{collections::HashSet, sync::OnceLock};

pub const MAX_TERMINALS_PER_GROUP: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitDirection {
    #[default]
    Horizontal,
    Vertical,
}

fn terminal_number(id: &str) -> Option<&str> {
    static PATTERN: OnceLock<regex::Regex> = OnceLock::new();
    PATTERN
        .get_or_init(|| {
            regex::Regex::new(
                r"(?i)^term(?:inal)?-([0-9]+)(?:-[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})?$",
            )
            .expect("terminal id regex")
        })
        .captures(id)
        .and_then(|captures| captures.get(1).map(|number| number.as_str()))
}

pub fn terminal_label(id: &str) -> String {
    terminal_number(id).map_or_else(|| id.to_owned(), |number| format!("Terminal {number}"))
}

/// Pass a unique suffix when the host's session inventory is incomplete.
pub fn next_terminal_id(existing: &[&str], unique_suffix: Option<uuid::Uuid>) -> String {
    let used: HashSet<_> = existing
        .iter()
        .filter_map(|id| terminal_number(id))
        .collect();
    let number = (1..)
        .find(|index| !used.contains(index.to_string().as_str()))
        .expect("finite terminal inventory");
    match unique_suffix {
        Some(suffix) => format!("term-{number}-{suffix}"),
        None => format!("term-{number}"),
    }
}

/// A surface key is anchored to the original terminal, even when another
/// member becomes active or the original member closes. The caller owns
/// the outer right-panel/per-thread surface list and host sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSurface {
    resource_id: String,
    members: Vec<String>,
    active: usize,
    direction: SplitDirection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseMember {
    Unknown,
    Remaining,
    RemoveSurface,
}

impl TerminalSurface {
    pub fn new(initial_id: String) -> Self {
        Self {
            resource_id: initial_id.clone(),
            members: vec![initial_id],
            active: 0,
            direction: SplitDirection::Horizontal,
        }
    }

    pub fn surface_id(&self) -> String {
        format!("terminal:{}", self.resource_id)
    }

    pub fn members(&self) -> &[String] {
        &self.members
    }

    pub fn active(&self) -> &str {
        &self.members[self.active]
    }

    pub fn direction(&self) -> SplitDirection {
        self.direction
    }

    /// A host label overrides the active session's generated label, not
    /// the display label for the original session.
    pub fn title(&self, host_label: Option<&str>) -> String {
        host_label.map_or_else(|| terminal_label(self.active()), str::to_owned)
    }

    /// The caller authorizes/launches the member separately. A new split
    /// activates that member and sets the orientation for the entire group.
    pub fn split(&mut self, terminal_id: String, direction: SplitDirection) -> bool {
        if self.members.len() >= MAX_TERMINALS_PER_GROUP || self.members.contains(&terminal_id) {
            return false;
        }
        self.members.push(terminal_id);
        self.active = self.members.len() - 1;
        self.direction = direction;
        true
    }

    pub fn activate(&mut self, terminal_id: &str) -> bool {
        let Some(index) = self.members.iter().position(|id| id == terminal_id) else {
            return false;
        };
        self.active = index;
        true
    }

    /// On RemoveSurface the caller removes the whole tab. For another
    /// selected split pane, keep it selected or fall back to the last.
    pub fn close(&mut self, terminal_id: &str) -> CloseMember {
        let Some(index) = self.members.iter().position(|id| id == terminal_id) else {
            return CloseMember::Unknown;
        };
        if self.members.len() == 1 {
            return CloseMember::RemoveSurface;
        }
        self.members.remove(index);
        match index.cmp(&self.active) {
            std::cmp::Ordering::Less => self.active -= 1,
            std::cmp::Ordering::Equal => self.active = self.members.len() - 1,
            std::cmp::Ordering::Greater => {}
        }
        CloseMember::Remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocation_uses_lowest_unused_number_and_optional_host_disambiguation() {
        let suffix = uuid::Uuid::parse_str("12345678-1234-1234-1234-123456789abc").unwrap();
        assert_eq!(next_terminal_id(&[], None), "term-1");
        assert_eq!(
            next_terminal_id(&["term-1", "terminal-3", "ssh"], Some(suffix)),
            format!("term-2-{suffix}"),
        );
        assert_eq!(
            terminal_label(&format!("TERMINAL-002-{suffix}")),
            "Terminal 002"
        );
        assert_eq!(terminal_label("term-2-user"), "term-2-user");
        assert_eq!(terminal_label("project-shell"), "project-shell");
        assert_eq!(terminal_label("term-١"), "term-١");
    }

    #[test]
    fn new_split_sets_the_group_orientation_and_the_active_caption() {
        let mut surface = TerminalSurface::new("term-1".into());
        assert_eq!(surface.surface_id(), "terminal:term-1");
        assert_eq!(surface.direction(), SplitDirection::Horizontal);
        assert!(surface.split("term-2".into(), SplitDirection::Vertical));
        assert_eq!(surface.direction(), SplitDirection::Vertical);
        assert_eq!(surface.title(None), "Terminal 2");
        assert_eq!(surface.title(Some("Project tasks")), "Project tasks");
        assert!(surface.split("term-3".into(), SplitDirection::Horizontal));
        assert_eq!(surface.direction(), SplitDirection::Horizontal);
        assert!(surface.activate("term-1"));
        assert_eq!(surface.title(None), "Terminal 1");
        assert_eq!(surface.surface_id(), "terminal:term-1");
    }

    #[test]
    fn closing_inactive_members_keeps_selection_and_closing_active_selects_last() {
        let mut surface = TerminalSurface::new("term-1".into());
        for number in 2..=4 {
            assert!(surface.split(format!("term-{number}"), SplitDirection::Vertical));
        }
        assert!(surface.activate("term-2"));
        assert_eq!(surface.close("term-1"), CloseMember::Remaining);
        assert_eq!(surface.active(), "term-2");
        assert_eq!(surface.surface_id(), "terminal:term-1");
        assert_eq!(surface.close("term-2"), CloseMember::Remaining);
        assert_eq!(surface.active(), "term-4");
        assert_eq!(surface.close("term-3"), CloseMember::Remaining);
        assert_eq!(surface.close("term-4"), CloseMember::RemoveSurface);
    }

    #[test]
    fn rejected_commands_do_not_redirect_or_mutate_the_group() {
        let mut surface = TerminalSurface::new("term-1".into());
        for number in 2..=4 {
            assert!(surface.split(format!("term-{number}"), SplitDirection::Vertical));
        }
        let original = surface.clone();
        assert!(!surface.split("term-5".into(), SplitDirection::Horizontal));
        assert!(!surface.activate("other-thread"));
        assert_eq!(surface.close("other-thread"), CloseMember::Unknown);
        assert_eq!(surface, original);
        surface.close("term-2");
        let original = surface.clone();
        assert!(!surface.split("term-3".into(), SplitDirection::Horizontal));
        assert_eq!(surface, original);
    }
}
