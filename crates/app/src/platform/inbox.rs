//! The way into iced for what happens outside it: AppKit callbacks and other threads.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use iced::Subscription;
use iced::futures::Stream;
use iced::futures::channel::mpsc;

/// A queue of messages for `update`. Messages may be sent from every thread and before the
/// first window exists; they wait until iced listens.
///
/// iced delivers a message from here *before* the key presses of the same turn reach the
/// widgets. What depends on typed text therefore has to run one step later, see
/// [`crate::commands::run_later`] and [`super::QuitFlow::ask`].
pub struct Inbox<Message> {
    sender: mpsc::UnboundedSender<Message>,
    feed: Feed<Message>,
}

/// The sending end of an [`Inbox`]. Cheap to clone.
pub struct Sender<Message>(mpsc::UnboundedSender<Message>);

impl<Message> Sender<Message> {
    /// Never blocks. A message for an app that has ended is dropped.
    pub fn send(&self, message: Message) {
        let _ = self.0.unbounded_send(message);
    }
}

impl<Message> Clone for Sender<Message> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<Message> fmt::Debug for Sender<Message> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Sender")
    }
}

impl<Message: Send + 'static> Inbox<Message> {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let (sender, receiver) = mpsc::unbounded();
        Self {
            sender,
            feed: Feed {
                id: NEXT.fetch_add(1, Ordering::Relaxed),
                receiver: Arc::new(Mutex::new(receiver)),
            },
        }
    }

    pub fn sender(&self) -> Sender<Message> {
        Sender(self.sender.clone())
    }

    /// Return this from the application's `subscription`, every time.
    pub fn subscription(&self) -> Subscription<Message> {
        Subscription::run_with(self.feed.clone(), Feed::clone)
    }
}

impl<Message: Send + 'static> Default for Inbox<Message> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Message> fmt::Debug for Inbox<Message> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Inbox({})", self.feed.id)
    }
}

/// The receiving end. It stays with the inbox, so a subscription that iced drops and starts
/// again loses nothing.
struct Feed<Message> {
    id: u64,
    receiver: Arc<Mutex<mpsc::UnboundedReceiver<Message>>>,
}

impl<Message> Clone for Feed<Message> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            receiver: self.receiver.clone(),
        }
    }
}

/// iced tells subscriptions apart by this.
impl<Message> Hash for Feed<Message> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl<Message> Stream for Feed<Message> {
    type Item = Message;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Message>> {
        let mut receiver = self.receiver.lock().unwrap_or_else(PoisonError::into_inner);
        Pin::new(&mut *receiver).poll_next(context)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use iced::futures::executor::block_on;
    use iced::futures::{FutureExt, StreamExt};

    #[test]
    fn messages_sent_before_anyone_listens_arrive_in_order() {
        let inbox = Inbox::new();
        let sender = inbox.sender();
        sender.send(1);
        std::thread::spawn({
            let sender = sender.clone();
            move || sender.send(2)
        })
        .join()
        .expect("sender thread");
        sender.send(3);
        let mut feed = inbox.feed.clone();
        let got: Vec<i32> =
            block_on(async { vec![feed.next().await, feed.next().await, feed.next().await] })
                .into_iter()
                .flatten()
                .collect();
        assert_eq!(got, [1, 2, 3]);
        // Nothing more is waiting, and the stream is not over.
        assert!(feed.next().now_or_never().is_none());
    }

    #[test]
    fn a_subscription_that_is_started_again_loses_nothing() {
        let inbox = Inbox::new();
        let sender = inbox.sender();
        let mut first = inbox.feed.clone();
        sender.send("a");
        assert_eq!(block_on(first.next()), Some("a"));
        drop(first);
        sender.send("b");
        let mut second = inbox.feed.clone();
        assert_eq!(block_on(second.next()), Some("b"));
    }

    #[test]
    fn each_inbox_is_its_own_subscription() {
        use std::collections::hash_map::DefaultHasher;
        let hash = |feed: &Feed<u8>| {
            let mut hasher = DefaultHasher::new();
            feed.hash(&mut hasher);
            hasher.finish()
        };
        let (a, b) = (Inbox::<u8>::new(), Inbox::<u8>::new());
        assert_ne!(hash(&a.feed), hash(&b.feed));
        assert_eq!(hash(&a.feed), hash(&a.feed.clone()));
        // Building the subscription twice must be possible: iced asks after every message.
        let _ = (a.subscription(), a.subscription());
    }

    #[test]
    fn sending_to_an_app_that_has_ended_is_quiet() {
        let inbox = Inbox::new();
        let sender = inbox.sender();
        drop(inbox);
        sender.send(1);
    }
}
