//! What a transformation has said so far, and when the host hears it.

use crate::message::{Message, MessageSink};
use std::cell::{Cell, RefCell};

/// The messages of one transformation.
///
/// A message reaches the sink as soon as it is produced, except inside a *rehearsal*: content
/// that is run to find out whether it produces anything, or whether what it depends on is ready
/// yet, and that is run again if it does. What a rehearsal says is held back until it is known
/// whether the same instructions will say it again.
#[derive(Debug, Default)]
pub(crate) struct Messages {
    said: RefCell<Vec<Message>>,
    rehearsals: Cell<usize>,
    sink: RefCell<Option<MessageSink>>,
}

/// A rehearsal in progress; [`Messages::accept`] or [`Messages::discard`] ends it.
#[must_use]
pub(crate) struct Rehearsal(usize);

impl Messages {
    pub(crate) fn set_sink(&self, sink: Option<MessageSink>) {
        *self.sink.borrow_mut() = sink;
    }

    pub(crate) fn say(&self, message: Message) {
        self.said.borrow_mut().push(message);
        self.publish(self.said.borrow().len() - 1);
    }

    /// Starts holding messages back.
    pub(crate) fn rehearse(&self) -> Rehearsal {
        self.rehearsals.set(self.rehearsals.get() + 1);
        Rehearsal(self.said.borrow().len())
    }

    /// Ends a rehearsal that turned out to be the performance: what it said stands.
    pub(crate) fn accept(&self, rehearsal: Rehearsal) {
        self.rehearsals.set(self.rehearsals.get().saturating_sub(1));
        self.publish(rehearsal.0);
    }

    /// Ends a rehearsal whose content runs again, taking back what it said.
    pub(crate) fn discard(&self, rehearsal: Rehearsal) -> Vec<Message> {
        self.rehearsals.set(self.rehearsals.get().saturating_sub(1));
        let mut said = self.said.borrow_mut();
        let start = rehearsal.0.min(said.len());
        said.split_off(start)
    }

    /// Hands the messages from `start` on to the sink, unless a rehearsal is in progress.
    fn publish(&self, start: usize) {
        if self.rehearsals.get() > 0 {
            return;
        }
        let Some(sink) = self.sink.borrow().clone() else {
            return;
        };
        // The sink is the host's code, so nothing stays borrowed while it runs.
        let fresh = self.said.borrow().get(start..).unwrap_or_default().to_vec();
        for message in &fresh {
            sink.send(message);
        }
    }

    pub(crate) fn all(&self) -> Vec<Message> {
        self.said.borrow().clone()
    }
}
