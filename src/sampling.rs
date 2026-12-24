//! At most one sample per view. While a stale job finishes, repeated
//! invalidations cost no threads or queued work. The next poll prepares
//! a fresh sample from the latest UI state.
use anyhow::Result;
use eframe::egui::Context;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};

type Job = Box<dyn FnOnce() + Send>;

pub(super) struct Pending<T> {
    worker: Option<Sender<Job>>,
    result: Option<Receiver<Result<T>>>,
    stale: bool,
}
impl<T> Default for Pending<T> {
    fn default() -> Self {
        Self {
            worker: None,
            result: None,
            stale: false,
        }
    }
}
impl<T: Send + 'static> Pending<T> {
    pub fn invalidate(&mut self) {
        self.stale = true;
    }
    pub fn poll<F>(&mut self, ctx: &Context, prepare: impl FnOnce() -> F) -> Option<Result<T>>
    where
        F: FnOnce() -> Result<T> + Send + 'static,
    {
        if let Some(rx) = &self.result {
            let result = match rx.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Sampling worker stopped")),
            };
            self.result = None;
            if !self.stale {
                return Some(result);
            }
        }
        if self.worker.is_none() {
            let (tx, jobs) = mpsc::channel::<Job>();
            if let Err(e) = std::thread::Builder::new()
                .name("sample".into())
                .spawn(move || {
                    for job in jobs {
                        job();
                    }
                })
            {
                return Some(Err(e.into()));
            }
            self.worker = Some(tx);
        }
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        let sample = prepare();
        let job = Box::new(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(sample))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Sampling worker stopped")));
            if send.send(result).is_ok() {
                ctx.request_repaint();
            }
        });
        if self.worker.as_ref().unwrap().send(job).is_err() {
            self.worker = None;
            return Some(Err(anyhow::anyhow!("Sampling worker stopped")));
        }
        self.stale = false;
        self.result = Some(recv);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesces_moves_and_discards_stale_results() {
        let ctx = Context::default();
        let mut pending = Pending::default();
        let (release, wait) = mpsc::channel();
        let (started, worker) = mpsc::channel();
        assert!(
            pending
                .poll(&ctx, || move || {
                    started.send(std::thread::current().id())?;
                    wait.recv()?;
                    Ok(0)
                })
                .is_none()
        );
        let id = worker
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        for _ in 0..1000 {
            pending.invalidate();
            assert!(
                pending
                    .poll(&ctx, || -> fn() -> Result<i32> {
                        panic!("queued stale work")
                    })
                    .is_none()
            );
        }
        release.send(()).unwrap();
        let start = std::time::Instant::now();
        loop {
            if let Some(result) = pending.poll(&ctx, || {
                move || {
                    assert_eq!(id, std::thread::current().id());
                    Ok(1001)
                }
            }) {
                assert_eq!(result.unwrap(), 1001);
                break;
            }
            assert!(start.elapsed().as_secs() < 5);
            std::thread::yield_now();
        }
    }
}
