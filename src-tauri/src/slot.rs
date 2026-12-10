//! Long work of which only one may run at a time: they would otherwise share one cancel flag.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::AppError;

/// Work that runs one at a time and can be cancelled.
#[derive(Default)]
pub struct Slot {
    running: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
}

/// Frees the slot when dropped.
pub struct Taken(Arc<AtomicBool>);

impl Drop for Taken {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl Slot {
    pub fn take(&self, busy: &str) -> Result<(Taken, Arc<AtomicBool>), AppError> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Err(AppError::new(busy));
        }
        self.cancel.store(false, Ordering::SeqCst);
        Ok((Taken(Arc::clone(&self.running)), Arc::clone(&self.cancel)))
    }

    pub fn is_taken(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_slot_refuses_a_second_run_until_the_first_ends() {
        let slot = Slot::default();
        let (taken, cancel) = slot.take("busy").unwrap();
        cancel.store(true, Ordering::SeqCst);
        assert_eq!(slot.take("busy").err().unwrap().to_string(), "busy");
        assert!(
            cancel.load(Ordering::SeqCst),
            "a refused run must not clear the cancel"
        );
        drop(taken);
        let (_taken, cancel) = slot.take("busy").unwrap();
        assert!(!cancel.load(Ordering::SeqCst));
    }
}
