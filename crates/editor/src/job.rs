//! Runs blocking work away from the UI thread.

use std::future::Future;

use iced::futures::channel::oneshot;

/// Runs `job` on a thread of its own and resolves with its result, for
/// `Task::perform`. `None` means the thread could not be started or died.
pub fn spawn<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Option<T>> + Send {
    let (sender, receiver) = oneshot::channel();
    let started = std::thread::Builder::new()
        .name("text-job".to_owned())
        .spawn(move || {
            let _ = sender.send(job());
        });
    async move {
        started.ok()?;
        receiver.await.ok()
    }
}
