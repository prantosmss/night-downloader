//! File-allocation policy for new downloads.
//!
//! The default is always `none`: the file grows as bytes arrive.  A reserving
//! mode is an opt-in Advanced choice and is only used when every guarded
//! condition holds for that particular download.  This module is pure logic so
//! the decision can be tested without touching a real disk.

/// Name of the hidden folder used when the user has not chosen a separate
/// unfinished-files folder.  It sits beside the finished file, on the same
/// drive, so finishing is an instant rename.
pub const UNFINISHED_FOLDER: &str = ".unfinished";

/// aria2's safe default: write only the bytes that arrive.
pub const MODE_NONE: &str = "none";
/// Fast reservation on NTFS.  aria2 calls this `falloc`; it can silently fall
/// back to zero-filling when the required privilege is missing, so it is only
/// emitted after a capability test succeeds.
pub const MODE_RESERVE_FAST: &str = "falloc";
/// Sets the full file length without writing zeros.  This is the unsafe
/// "reserve the whole file now" choice, hidden behind a second confirmation.
pub const MODE_RESERVE_FULL: &str = "trunc";

/// Plain note shown on a row when reserving was requested but cannot be used.
pub const FALLBACK_NOTE: &str = "Reserved space isn't available here, downloading normally.";

/// What the user asked for in Advanced settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    None,
    Fast,
    Full,
}

impl Choice {
    pub fn from_setting(value: &str) -> Self {
        match value {
            MODE_RESERVE_FAST => Self::Fast,
            MODE_RESERVE_FULL => Self::Full,
            _ => Self::None,
        }
    }

    /// The technical value written to the engine.
    pub fn mode(self) -> &'static str {
        match self {
            Self::None => MODE_NONE,
            Self::Fast => MODE_RESERVE_FAST,
            Self::Full => MODE_RESERVE_FULL,
        }
    }

    pub fn is_reserving(self) -> bool {
        self != Self::None
    }
}

/// What the disk actually supports.  The capability test is run once per
/// drive and only for reserving choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DriveFacts {
    /// The volume is NTFS, not FAT32, exFAT or a network share.
    pub ntfs: bool,
    /// The volume is a local fixed disk, not removable or remote.
    pub fixed: bool,
    /// Fast reservation works without falling back to zero-fill.
    pub fast_reservation: bool,
}

impl DriveFacts {
    pub fn usable(self) -> bool {
        self.ntfs && self.fixed && self.fast_reservation
    }
}

/// The decision for one download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub mode: &'static str,
    /// True while a reserving mode is preparing the file before data arrives.
    pub preparing: bool,
    /// Plain note for the row when the guarded fallback happened.
    pub note: Option<&'static str>,
}

impl Plan {
    pub const NONE: Self = Self {
        mode: MODE_NONE,
        preparing: false,
        note: None,
    };

    fn fallback() -> Self {
        Self {
            mode: MODE_NONE,
            preparing: false,
            note: Some(FALLBACK_NOTE),
        }
    }
}

/// True for every mode this app may ever emit.  `prealloc` and any unknown
/// mode are rejected because they can zero-fill the whole file.
pub fn is_safe_mode(mode: &str) -> bool {
    matches!(mode, MODE_NONE | MODE_RESERVE_FAST | MODE_RESERVE_FULL)
}

/// Decide the allocation mode for one download.
///
/// A reserving mode is used only when all of these are true:
/// - the remaining bytes fit in free space minus the safety floor;
/// - the staging drive is NTFS;
/// - it is a local fixed disk, not a network share or removable drive;
/// - the quick capability test passed.
pub fn plan(choice: Choice, remaining: u64, free: u64, floor: u64, facts: DriveFacts) -> Plan {
    if choice == Choice::None || remaining == 0 {
        // Nothing left to reserve, or the size is not known yet.  An unknown
        // size must never reach a mode that guesses at the final length.
        return Plan::NONE;
    }
    let fits = remaining <= free.saturating_sub(floor);
    if !fits || !facts.usable() {
        return Plan::fallback();
    }
    Plan {
        mode: choice.mode(),
        preparing: true,
        note: None,
    }
}

/// The value handed to the engine.  This is the last line of defence: even a
/// hand-edited settings file cannot make the app emit a zero-filling mode.
pub fn mode_for(plan: Plan) -> &'static str {
    if is_safe_mode(plan.mode) {
        plan.mode
    } else {
        MODE_NONE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn good_drive() -> DriveFacts {
        DriveFacts {
            ntfs: true,
            fixed: true,
            fast_reservation: true,
        }
    }

    #[test]
    fn the_default_is_always_none() {
        let plan = plan(Choice::None, 6 * GB, 100 * GB, 10 * GB, good_drive());
        assert_eq!(plan.mode, MODE_NONE);
        assert!(!plan.preparing);
        assert!(plan.note.is_none());
    }

    #[test]
    fn fast_reservation_needs_every_condition() {
        let conditions = [
            (true, true, true),
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ];
        for (ntfs, fixed, fast_reservation) in conditions {
            let facts = DriveFacts {
                ntfs,
                fixed,
                fast_reservation,
            };
            let wanted = plan(Choice::Fast, 6 * GB, 100 * GB, 10 * GB, facts);
            if facts.usable() {
                assert_eq!(wanted.mode, MODE_RESERVE_FAST);
                assert!(wanted.preparing);
            } else {
                assert_eq!(wanted.mode, MODE_NONE);
                assert_eq!(wanted.note, Some(FALLBACK_NOTE));
            }
        }
    }

    #[test]
    fn a_file_that_does_not_fit_falls_back_to_none() {
        let plan = plan(Choice::Fast, 95 * GB, 100 * GB, 10 * GB, good_drive());
        assert_eq!(plan.mode, MODE_NONE);
        assert_eq!(plan.note, Some(FALLBACK_NOTE));
    }

    #[test]
    fn the_unsafe_choice_can_only_use_a_safe_mode() {
        let safe = plan(Choice::Full, 6 * GB, 100 * GB, 10 * GB, good_drive());
        assert_eq!(safe.mode, MODE_RESERVE_FULL);
        assert!(is_safe_mode(safe.mode));
        let fallback = plan(
            Choice::Full,
            6 * GB,
            100 * GB,
            10 * GB,
            DriveFacts::default(),
        );
        assert_eq!(fallback.mode, MODE_NONE);
    }

    #[test]
    fn no_plan_can_ever_emit_a_zero_filling_mode() {
        for choice in [Choice::None, Choice::Fast, Choice::Full] {
            for free in [0, GB, 100 * GB] {
                for usable in [false, true] {
                    let facts = DriveFacts {
                        ntfs: usable,
                        fixed: usable,
                        fast_reservation: usable,
                    };
                    let decided = plan(choice, 6 * GB, free, 10 * GB, facts);
                    assert!(is_safe_mode(mode_for(decided)));
                    assert_ne!(decided.mode, "prealloc");
                }
            }
        }
    }

    #[test]
    fn settings_values_map_to_the_safe_choices() {
        assert_eq!(Choice::from_setting("none"), Choice::None);
        assert_eq!(Choice::from_setting("falloc"), Choice::Fast);
        assert_eq!(Choice::from_setting("trunc"), Choice::Full);
        assert_eq!(Choice::from_setting("prealloc"), Choice::None);
        assert_eq!(Choice::from_setting("nonsense"), Choice::None);
    }
}
