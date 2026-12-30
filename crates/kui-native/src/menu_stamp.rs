use kui_core::WindowId;

/// Which bar `pump_menu_bar` last handed the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppliedBar {
    /// The standard bar: no window declared one, or the front
    /// window draws its own declaration and the platform's is the standard.
    Standard,
    /// A window's declaration, at that revision.
    Declared(WindowId, u64),
}

impl AppliedBar {
    /// AppKit supplies Edit for an empty declaration and for a custom bar
    /// that asks to sit beside the standard menus.
    pub(super) fn uses_standard_edit(self, bar: Option<&kui_core::MenuBar>) -> bool {
        self == Self::Standard || bar.is_some_and(|b| b.is_empty() || b.standard_menus)
    }

    /// An index names a row of the bar that was up when it was picked.
    /// Check before resolving a path, including rows that replay a chord.
    pub(super) fn accepts(self, applied: Option<Self>) -> bool {
        applied == Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverting_to_the_standard_bar_keeps_edit_commands_current() {
        let stamp = AppliedBar::Declared(WindowId::MAIN, 2);
        assert!(stamp.uses_standard_edit(Some(&kui_core::MenuBar::default())));
        assert!(AppliedBar::Standard.uses_standard_edit(None));
    }

    #[test]
    fn a_queued_pick_requires_the_same_window_and_revision() {
        let old = AppliedBar::Declared(WindowId::MAIN, 1);
        assert!(old.accepts(Some(old)));
        assert!(!old.accepts(None));
        for current in [
            AppliedBar::Standard,
            AppliedBar::Declared(WindowId(42), 1),
            AppliedBar::Declared(WindowId::MAIN, 2),
        ] {
            assert!(!current.accepts(Some(old)));
        }
    }
}
