//! 部件的下载与装配分开计时。调用方决定每帧预算和需要预读的文件。
use bevy::platform::time::Instant;
use std::{sync::Mutex, time::Duration};

pub struct FrameBudget {
    remaining: Duration,
}

impl FrameBudget {
    pub fn new(limit: Duration) -> Self {
        Self { remaining: limit }
    }

    /// 预算用尽仍允许预读。仅就绪并完成装配的部件计入本帧耗时。
    pub fn prepare<T>(&mut self, prefetch: impl FnOnce(), assemble: impl FnOnce() -> Option<T>) -> Option<T> {
        if self.remaining.is_zero() {
            prefetch();
            return None;
        }
        let start = Instant::now();
        let value = assemble()?;
        self.remaining = self.remaining.saturating_sub(start.elapsed());
        Some(value)
    }
}

/// 预览请求可能乱序返回。切换或关闭时调用 begin，完成时复核代次。
pub struct LatestRequest<T>(Mutex<(u32, Option<T>)>);

impl<T> LatestRequest<T> {
    pub const fn new() -> Self {
        Self(Mutex::new((0, None)))
    }

    pub fn begin(&self) -> u32 {
        let mut state = self.0.lock().unwrap();
        state.0 = state.0.wrapping_add(1);
        state.1 = None;
        state.0
    }

    pub fn is_current(&self, revision: u32) -> bool {
        self.0.lock().unwrap().0 == revision
    }

    pub fn complete(&self, revision: u32, value: T) {
        let mut state = self.0.lock().unwrap();
        if state.0 == revision {
            state.1 = Some(value);
        }
    }

    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap().1.take()
    }
}

impl<T> Default for LatestRequest<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_results_cannot_replace_new_gear() {
        let slot = LatestRequest::new();
        let old = slot.begin();
        let new = slot.begin();
        slot.complete(new, Ok(2));
        slot.complete(old, Err("迟到"));
        assert_eq!(slot.take(), Some(Ok(2)));
        assert_eq!(slot.take(), None);
        slot.complete(new, Ok(3));
        slot.begin();
        assert_eq!(slot.take(), None);
        assert!(!slot.is_current(new));
        let retry = slot.begin();
        slot.complete(retry, Err("失败"));
        assert_eq!(slot.take(), Some(Err("失败")));
        slot.complete(slot.begin(), Ok(4));
        assert_eq!(slot.take(), Some(Ok(4)));
    }

    #[test]
    fn prefetch_after_budget() {
        let mut requested = false;
        let mut frame = FrameBudget::new(Duration::ZERO);
        assert_eq!(frame.prepare(|| requested = true, || panic!()), None::<u32>);
        assert!(requested);
        let mut frame = FrameBudget::new(Duration::from_secs(1));
        assert_eq!(frame.prepare(|| panic!(), || None::<u32>), None);
        assert_eq!(frame.prepare(|| panic!(), || Some(1)), Some(1));
    }
}
