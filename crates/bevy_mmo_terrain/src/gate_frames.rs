//! 场景机关的通行格、碰撞面和显示变换取同一采样帧。静态地图不持有播放状态。
use crate::collision::{Blocking, Models};
use bevy::prelude::*;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    io,
};

#[derive(Clone, Copy, Deserialize, PartialEq)]
struct Segment(usize, usize);

impl Segment {
    fn read(self, source: &[u8], stride: usize) -> io::Result<&[u8]> {
        if self.1 % stride == 0 && self.0 <= source.len() && self.1 <= source.len() - self.0 {
            Ok(&source[self.0..self.0 + self.1])
        } else {
            Err(io::Error::other(format!("机关几何偏移 {} 长度 {} 无效", self.0, self.1)))
        }
    }
}

fn flags<'de, D: serde::Deserializer<'de>>(reader: D) -> Result<Vec<u8>, D::Error> {
    let s = <&str>::deserialize(reader)?;
    if !s.is_ascii() || s.len() % 2 != 0 {
        return Err(serde::de::Error::custom("机关格编码长度错误"));
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(serde::de::Error::custom)).collect()
}

#[derive(Deserialize)]
struct Frame {
    #[serde(deserialize_with = "flags")]
    flags: Vec<u8>,
    walls: Segment,
    support: Segment,
    transform: [f32; 12],
    #[serde(default)]
    extra_transforms: Vec<[f32; 12]>,
}

#[derive(Deserialize)]
struct Gate {
    index: usize,
    object: i64,
    #[serde(default)]
    extra_objects: Vec<i64>,
    cells: Vec<usize>,
    #[serde(deserialize_with = "flags")]
    base: Vec<u8>,
    open: Vec<Frame>,
    close: Vec<Frame>,
    #[serde(skip)]
    opening: bool,
    #[serde(skip)]
    elapsed: Option<f64>,
    #[serde(skip)]
    tick: usize,
    #[serde(skip)]
    applied: Option<(bool, usize)>,
    #[serde(skip)]
    layer: Models,
}

impl Gate {
    fn frame(&self) -> &Frame {
        if self.opening { &self.open[self.tick] } else { &self.close[self.tick] }
    }

    fn set(&mut self, value: i32, enter: bool) {
        self.elapsed = None;
        if value == 3 && !enter {
            return;
        }
        self.opening = value == 1;
        if enter {
            self.tick = if self.opening { self.open.len() } else { self.close.len() } - 1;
        } else {
            self.tick = 0;
            self.elapsed = Some(0.);
        }
    }
}

#[derive(Deserialize)]
pub struct Gates {
    fps: u32,
    remove: [Segment; 2],
    gates: Vec<Gate>,
    #[serde(skip)]
    geometry: Vec<u8>,
}

fn strip<const N: usize>(data: &mut Vec<u8>, removed: &[u8]) -> io::Result<()> {
    if data.len() % N != 0 {
        return Err(io::Error::other("场景几何长度无效"));
    }
    let mut counts = HashMap::<&[u8], usize>::new();
    for part in removed.chunks_exact(N) {
        *counts.entry(part).or_default() += 1;
    }
    let mut dest = 0;
    for i in (0..data.len()).step_by(N) {
        if let Some(n) = counts.get_mut(&data[i..i + N])
            && *n > 0
        {
            *n -= 1;
        } else {
            if i != dest {
                data.copy_within(i..i + N, dest);
            }
            dest += N;
        }
    }
    if counts.values().any(|&n| n != 0) {
        return Err(io::Error::other("场景和机关几何版本不符"));
    }
    data.truncate(dest);
    Ok(())
}

impl Gates {
    pub fn read(
        raw: &[u8],
        geometry: Vec<u8>,
        blocking: &Blocking,
        walls: &mut Vec<u8>,
        surfaces: &mut Vec<u8>,
        count: usize,
    ) -> io::Result<Self> {
        let mut doc: Self = serde_json::from_slice(raw)?;
        if doc.gates.len() != count || !(1..=240).contains(&doc.fps) {
            return Err(io::Error::other("场景机关数量或采样率不符"));
        }
        let mut used = HashSet::new();
        let mut objects = HashSet::new();
        for (i, g) in doc.gates.iter_mut().enumerate() {
            if g.index != i
                || std::iter::once(&g.object).chain(&g.extra_objects).any(|&object| !objects.insert(object))
                || (g.cells.is_empty() && g.extra_objects.is_empty())
                || g.cells.len() != g.base.len()
                || g.cells
                    .iter()
                    .zip(&g.base)
                    .any(|(&cell, flag)| !used.insert(cell) || blocking.raw[8..].get(cell) != Some(flag))
                || g.open.len() < 2
                || g.close.len() < 2
            {
                return Err(io::Error::other(format!("机关 {i} 与场景阻挡不符")));
            }
            for f in g.open.iter().chain(&g.close) {
                if f.flags.len() != g.cells.len() || f.extra_transforms.len() != g.extra_objects.len()
                    || !f.transform.iter().chain(f.extra_transforms.iter().flatten()).all(|v| v.is_finite()) {
                    return Err(io::Error::other(format!("机关 {i} 帧无效")));
                }
                f.walls.read(&geometry, 36)?;
                f.support.read(&geometry, 44)?;
            }
            g.set(0, true);
        }
        strip::<36>(walls, doc.remove[0].read(&geometry, 36)?)?;
        strip::<44>(surfaces, doc.remove[1].read(&geometry, 44)?)?;
        doc.geometry = geometry;
        Ok(doc)
    }

    pub fn advance(&mut self, dt: f64) {
        for g in &mut self.gates {
            if let Some(t) = g.elapsed {
                let last = if g.opening { g.open.len() } else { g.close.len() } - 1;
                let time = t + dt;
                g.tick = ((time * self.fps as f64) as usize).min(last);
                g.elapsed = (g.tick < last).then_some(time);
            }
        }
    }

    pub fn enter(&mut self, states: &[i32]) {
        for g in &mut self.gates {
            g.set(states.get(g.index).copied().unwrap_or(0), true);
        }
    }

    pub fn change(&mut self, index: usize, value: i32) {
        if let Some(g) = self.gates.get_mut(index) {
            g.set(value, false);
        }
    }

    pub fn pose(&self, object: i64) -> Option<Transform> {
        let m = self.gates.iter().find_map(|g| {
            let frame = g.frame();
            if g.object == object {
                Some(&frame.transform)
            } else {
                let index = g.extra_objects.iter().position(|&id| id == object)?;
                frame.extra_transforms.get(index)
            }
        })?;
        Some(Transform::from_matrix(Mat4::from_cols_array(&[
            m[0], m[4], m[8], 0., m[1], m[5], m[9], 0., m[2], m[6], m[10], 0., m[3], m[7], m[11], 1.,
        ])))
    }

    pub fn apply(&mut self, grid: &mut Blocking, models: &mut Models, [width, height]: [usize; 2]) -> io::Result<bool> {
        if self.gates.iter().all(|g| g.applied == Some((g.opening, g.tick))) {
            return Ok(false);
        }
        // 同一空间桶可能含两扇门，按添加的逆序移除，保留桶里的静态面。
        for g in self.gates.iter().rev() {
            models.remove_layer(&g.layer);
        }
        let mut changed = false;
        for g in &mut self.gates {
            if g.applied != Some((g.opening, g.tick)) {
                let f = g.frame();
                for (&i, &byte) in g.cells.iter().zip(&f.flags) {
                    changed |= grid.raw[8 + i] != byte;
                    grid.raw[8 + i] = byte;
                }
                let previous = g.applied.map(|(open, i)| if open { &g.open[i] } else { &g.close[i] });
                if previous.is_none_or(|p| p.walls != f.walls || p.support != f.support) {
                    changed = true;
                    g.layer = Models::read(
                        f.walls.read(&self.geometry, 36)?,
                        f.support.read(&self.geometry, 44)?,
                        [width * 2, height * 2],
                    )?;
                }
                g.applied = Some((g.opening, g.tick));
            }
            models.add_layer(&g.layer)?;
        }
        Ok(changed)
    }
}
