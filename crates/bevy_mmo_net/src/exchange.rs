//! 在途异步请求：派发一个请求，每帧轮询一次结果。
//! 请求内容、结果处理与界面状态由游戏侧给出，引擎只负责派发与轮询。
use bevy::{
    prelude::*,
    tasks::{ConditionalSend, IoTaskPool, Task, futures_lite::future},
};

/// 同一时刻只有一个在途请求。派发新的请求会替换掉尚未完成的旧请求。
pub struct Exchange<T> {
    task: Option<Task<T>>,
}

impl<T> Default for Exchange<T> {
    fn default() -> Self {
        Self { task: None }
    }
}

impl<T: ConditionalSend + 'static> Exchange<T> {
    /// 派发一个请求。旧请求被丢弃后不再轮询。
    pub fn request(&mut self, request: impl Future<Output = T> + ConditionalSend + 'static) {
        self.task = Some(IoTaskPool::get().spawn(request));
    }

    /// 在途请求完成时取出结果；没有在途请求或尚未完成时返回空。
    pub fn poll(&mut self) -> Option<T> {
        let reply = future::block_on(future::poll_once(self.task.as_mut()?))?;
        self.task = None;
        Some(reply)
    }

    /// 是否有在途请求。
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::tasks::TaskPool;

    // 任务可能已在池里跑完，也可能还没开始，轮询到有结果为止。
    fn finish(exchange: &mut Exchange<u32>) -> u32 {
        for _ in 0..10_000 {
            if let Some(value) = exchange.poll() {
                return value;
            }
            std::thread::yield_now();
        }
        panic!("在途请求一直没有完成");
    }

    #[test]
    fn finished_request_is_delivered_once() {
        IoTaskPool::get_or_init(TaskPool::default);
        let mut exchange = Exchange::<u32>::default();
        assert!(!exchange.busy());
        assert_eq!(exchange.poll(), None);
        exchange.request(async { 5 });
        assert!(exchange.busy());
        assert_eq!(finish(&mut exchange), 5);
        assert!(!exchange.busy());
        assert_eq!(exchange.poll(), None);
    }

    #[test]
    fn a_new_request_replaces_the_pending_one() {
        IoTaskPool::get_or_init(TaskPool::default);
        let mut exchange = Exchange::<u32>::default();
        exchange.request(async { 1 });
        exchange.request(async { 2 });
        assert_eq!(finish(&mut exchange), 2);
    }
}
