//! Each view owns one pending sample. Invalidation drops the receiver, so a
//! result can never be applied to another session, address, or list of rows.
use anyhow::Result;
use eframe::egui::Context;
use std::sync::mpsc::{self, Receiver, TryRecvError};

pub(super) struct Pending<T>(Option<Receiver<Result<T>>>);
impl<T> Default for Pending<T> {
    fn default() -> Self {
        Self(None)
    }
}
impl<T: Send + 'static> Pending<T> {
    pub fn invalidate(&mut self) {
        self.0 = None;
    }
    pub fn poll<F>(&mut self, ctx: &Context, prepare: impl FnOnce() -> F) -> Option<Result<T>>
    where
        F: FnOnce() -> Result<T> + Send + 'static,
    {
        if let Some(rx) = &self.0 {
            let result = match rx.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Sampling worker stopped")),
            };
            self.invalidate();
            return Some(result);
        }
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        let sample = prepare();
        if let Err(e) = std::thread::Builder::new()
            .name("sample".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(sample))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Sampling worker stopped")));
                if send.send(result).is_ok() {
                    ctx.request_repaint();
                }
            })
        {
            return Some(Err(e.into()));
        }
        self.0 = Some(recv);
        None
    }
}
