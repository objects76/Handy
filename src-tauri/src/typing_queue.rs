//! Keeps the parts of a dictation in order. Each part is transcribed and
//! typed on its own task, and a short one could overtake the one before it.

use std::sync::{Mutex, PoisonError};

use tokio::sync::oneshot;

use crate::audio_toolkit::chunking::needs_space_between;
use crate::enter_listener::EnterListener;

/// What a finished part passes on to the next one.
struct Finished {
    session: u64,
    last_char: Option<char>,
    last_entry: Option<i64>,
    enter: Option<EnterListener>,
}

static LAST: Mutex<Option<oneshot::Receiver<Finished>>> = Mutex::new(None);

/// One part's place in the queue. The next part waits until this is dropped.
pub struct TypingTurn {
    session: u64,
    before: Option<oneshot::Receiver<Finished>>,
    done: Option<oneshot::Sender<Finished>>,
    last_char: Option<char>,
    /// The latest history entry of this dictation.
    last_entry: Option<i64>,
    /// Listens since the last part was typed.
    enter: Option<EnterListener>,
}

impl TypingTurn {
    /// Joins the queue. Call in the order the parts were spoken.
    pub fn join(session: u64) -> Self {
        let (done, next) = oneshot::channel();
        let before = LAST
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(next);
        Self {
            session,
            before,
            done: Some(done),
            last_char: None,
            last_entry: None,
            enter: None,
        }
    }

    /// The recording session this part belongs to.
    pub fn session(&self) -> u64 {
        self.session
    }

    /// Waits until every part before this one is typed or has given up.
    pub async fn wait(&mut self) {
        let Some(before) = self.before.take() else {
            return;
        };
        if let Ok(finished) = before.await {
            if finished.session == self.session {
                self.last_char = finished.last_char;
                self.last_entry = finished.last_entry;
                self.enter = finished.enter;
            }
        }
    }

    /// Whether an earlier part of this dictation was typed.
    pub fn follows_text(&self) -> bool {
        self.last_char.is_some()
    }

    /// The history entry of the latest part, this one included once saved.
    pub fn last_entry(&self) -> Option<i64> {
        self.last_entry
    }

    /// Records that this part was saved as history entry `id`.
    pub fn saved_as(&mut self, id: i64) {
        self.last_entry = Some(id);
    }

    /// Starts listening for an Enter that sends this part, for the next one.
    /// Call right before typing it: the user may press Enter as soon as it shows.
    pub fn listen_for_enter(&mut self) {
        self.enter = Some(EnterListener::start());
    }

    /// Whether the user pressed Enter after the last part was typed. Ends the
    /// listening.
    pub fn enter_pressed(&mut self) -> bool {
        self.enter.take().is_some_and(|enter| enter.pressed())
    }

    /// `text`, spaced from the part typed before it unless the user pressed
    /// Enter in between. Ends the listening.
    pub fn spaced(&mut self, text: String) -> String {
        if self.enter_pressed() {
            return text;
        }
        match (self.last_char, text.chars().next()) {
            (Some(last), Some(first)) if needs_space_between(last, first) => format!(" {text}"),
            _ => text,
        }
    }

    /// Records that `text` was typed.
    pub fn typed(&mut self, text: &str) {
        self.last_char = text.chars().last().or(self.last_char);
    }
}

impl Drop for TypingTurn {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            let _ = done.send(Finished {
                session: self.session,
                last_char: self.last_char,
                last_entry: self.last_entry,
                enter: self.enter.take(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    // One test, because the queue is global.
    #[tokio::test]
    async fn parts_are_typed_in_order_and_spaced() {
        let typed = Arc::new(Mutex::new(String::new()));
        // The first part is the slowest.
        let parts = [
            (1, "안녕하세요.", 60),
            (1, "", 0),
            (1, "반갑습니다.", 20),
            (1, "你好。", 0),
            (1, "再见。", 0),
            (2, "New", 0),
        ];
        let tasks: Vec<_> = parts
            .into_iter()
            .enumerate()
            .map(|(index, (session, text, delay))| {
                let mut turn = TypingTurn::join(session);
                let typed = Arc::clone(&typed);
                tokio::spawn(async move {
                    turn.wait().await;
                    // The parts before it are saved, those of another
                    // dictation don't count.
                    let entry = i64::try_from(index).unwrap();
                    let first = text == "안녕하세요." || session == 2;
                    assert_eq!(turn.last_entry(), (!first).then(|| entry - 1));
                    turn.saved_as(entry);
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                    let text = turn.spaced(text.to_string());
                    typed.lock().unwrap().push_str(&text);
                    turn.typed(&text);
                })
            })
            .collect();
        for task in tasks {
            task.await.unwrap();
        }
        assert_eq!(
            *typed.lock().unwrap(),
            "안녕하세요. 반갑습니다.你好。再见。New"
        );
    }
}
