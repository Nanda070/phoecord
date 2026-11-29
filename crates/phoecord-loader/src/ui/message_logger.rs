//! What a message row shows for a logged message (task 2.3.4).
//!
//! Pure data in, accessory out. The row is `chat::row_view::RowView`; its render function is
//! located by [`crate::found::View::MessageRow`]. The hook on it is `hooks::message_row`, on the
//! view-render wrap of task 2.3.10; it wraps the element the client drew and does not rewrite the
//! message's content. What is logged about a message comes from the `message_logger` plugin's
//! `Marks`.

/// What accessory, if any, a message row should show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Accessory {
    /// Strikethrough tint and a "deleted" indicator.
    Deleted,
    /// Shows `history` (oldest first) on hover; the current content is not part of it.
    Edited { history: Vec<String> },
}

/// A message's logged state (a `Mark` of the `message_logger` plugin).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageState {
    pub deleted: bool,
    /// Earlier versions, oldest first; empty if the message was never edited.
    pub history: Vec<String>,
}

impl Accessory {
    /// `None` for an untouched message. A deleted message always wins over its edit history: once
    /// deleted, what it used to say stops mattering for the row's own accessory (the history is
    /// still there in `state.history` for whoever reads it directly).
    pub fn for_message(state: &MessageState) -> Option<Accessory> {
        if state.deleted {
            return Some(Accessory::Deleted);
        }
        if state.history.is_empty() {
            return None;
        }
        Some(Accessory::Edited {
            history: state.history.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_message_has_no_accessory() {
        assert_eq!(Accessory::for_message(&MessageState::default()), None);
    }

    #[test]
    fn edited_message_carries_its_history_oldest_first() {
        let state = MessageState {
            deleted: false,
            history: vec!["first".into(), "second".into()],
        };
        assert_eq!(
            Accessory::for_message(&state),
            Some(Accessory::Edited {
                history: vec!["first".into(), "second".into()]
            })
        );
    }

    #[test]
    fn a_deleted_message_shows_deleted_even_with_edit_history() {
        let state = MessageState {
            deleted: true,
            history: vec!["edited once".into()],
        };
        assert_eq!(Accessory::for_message(&state), Some(Accessory::Deleted));
    }
}
