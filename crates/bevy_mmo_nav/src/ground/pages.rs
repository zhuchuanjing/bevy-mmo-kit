//! 碰撞、支撑面与通行方向同属当前地图。跨图丢弃旧任务，不能让旧图的迟到响应改写新图。
use super::Ground;
use bevy::{
    prelude::Vec2,
    tasks::{Task, block_on, poll_once},
};
use std::{
    collections::{HashSet, VecDeque},
    io,
};

type Load = fn(String) -> Task<Result<Vec<u8>, String>>;
struct Request {
    name: String,
    task: Task<Result<Vec<u8>, String>>,
    attempts: u8,
}
#[derive(Default)]
pub(super) struct Window {
    anchor: Option<Vec2>,
    active: Vec<Request>,
    queued: VecDeque<String>,
}

impl Ground {
    pub fn region_ready(&self, p: Vec2) -> bool {
        self.models.ready_at(p) && self.blocking.ready_at(p)
    }

    pub fn pending_pages(&self, p: Vec2, radius: f32) -> Vec<String> {
        let mut pages = self.models.pending_pages(p, radius);
        pages.extend(self.blocking.pending_pages(p, radius));
        let mut seen = HashSet::new();
        pages.retain(|name| seen.insert(name.clone()));
        pages
    }
    pub fn install_page(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        if !self.blocking.install_page(name, data)? {
            self.models.install_page(name, data)?;
        }
        Ok(())
    }

    /// 本地初始定位。页内容使用与网络路径相同的摘要和区域校验。
    pub fn load_region(
        &mut self,
        p: Vec2,
        radius: f32,
        mut read: impl FnMut(&str) -> io::Result<Vec<u8>>,
    ) -> io::Result<()> {
        for name in self.pending_pages(p, radius) {
            self.install_page(&name, &read(&name)?)?;
        }
        Ok(())
    }

    /// 角色入场前只等待脚下和附近的页。相邻分区并发读取，失败不允许空碰撞入场。
    pub async fn prepare_region(&mut self, p: Vec2, load: Load) -> io::Result<()> {
        let jobs = self
            .pending_pages(p, 16.)
            .into_iter()
            .map(|name| (load(name.clone()), name))
            .collect::<Vec<_>>();
        for (task, name) in jobs {
            let mut result = task.await;
            for _ in 0..2 {
                if result.is_ok() {
                    break;
                }
                result = load(name.clone()).await;
            }
            let data = result
                .map_err(|e| io::Error::other(format!("地图 {} 阻挡页 {name} {e}", self.map)))?;
            self.install_page(&name, &data)?;
        }
        Ok(())
    }

    /// 入场期间等待 16 米，随后按当前位置预取 96 米，超过 144 米回收。
    /// 每帧最多接收两页，最多四个下载，移动不足 8 米时复用候选队列。
    pub fn stream_region(&mut self, p: Vec2, entering: bool, load: Load) -> io::Result<bool> {
        if !p.is_finite() {
            return Err(io::Error::other("阻挡中心坐标无效"));
        }
        if self
            .window
            .anchor
            .is_none_or(|a| a.distance_squared(p) >= 64.)
        {
            self.models.retain_pages(p, 144.);
            self.blocking.retain_pages(p, 144.);
            let pages = self.pending_pages(p, if entering { 16. } else { 96. });
            self.window.active.retain(|job| pages.contains(&job.name));
            self.window.queued = pages
                .into_iter()
                .filter(|n| !self.window.active.iter().any(|job| &job.name == n))
                .collect();
            self.window.anchor = Some(p);
        }
        let mut applied = 0;
        let mut i = 0;
        while i < self.window.active.len() && applied < 2 {
            let job = &mut self.window.active[i];
            let Some(data) = block_on(poll_once(&mut job.task)) else {
                i += 1;
                continue;
            };
            if data.is_err() && job.attempts < 3 {
                job.task = load(job.name.clone());
                job.attempts += 1;
                i += 1;
                continue;
            }
            let name = self.window.active.swap_remove(i).name;
            let bytes =
                data.map_err(|e| io::Error::other(format!("地图 {} 阻挡页 {name} {e}", self.map)))?;
            self.install_page(&name, &bytes)?;
            applied += 1;
        }
        while self.window.active.len() < 4 {
            let Some(name) = self.window.queued.pop_front() else {
                break;
            };
            self.window.active.push(Request {
                task: load(name.clone()),
                name,
                attempts: 1,
            });
        }
        let ready = self.window.active.is_empty() && self.window.queued.is_empty();
        if entering && ready {
            self.window.anchor = None;
        }
        Ok(ready)
    }
}
