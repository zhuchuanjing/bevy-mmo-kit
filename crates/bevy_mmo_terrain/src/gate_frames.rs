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
struct CollisionFrame {
    #[serde(deserialize_with = "flags")]
    flags: Vec<u8>,
    walls: Segment,
    support: Segment,
}

#[derive(Deserialize)]
struct Frame {
    #[serde(flatten)]
    original: CollisionFrame,
    combined: Option<CollisionFrame>,
    transform: [f32; 12],
    #[serde(default)]
    extra_transforms: Vec<[f32; 12]>,
}

#[derive(Deserialize)]
struct Switch {
    index: usize,
    objects: Vec<i64>,
}

#[derive(Deserialize)]
struct Gate {
    switch: Option<Switch>,
    #[serde(skip)]
    enabled: bool,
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
    applied: Option<(bool, usize, bool)>,
    #[serde(skip)]
    layer: Models,
}

impl Gate {
    fn frame(&self) -> &Frame {
        if self.opening { &self.open[self.tick] } else { &self.close[self.tick] }
    }

    fn collision(&self, opening: bool, tick: usize, enabled: bool) -> &CollisionFrame {
        let frame = if opening { &self.open[tick] } else { &self.close[tick] };
        if enabled { frame.combined.as_ref().expect("缺少已校验的组合帧") } else { &frame.original }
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
            // 附加开关与主轨共用采样时钟，格子仍只归这一条轨道。
            if let Some(switch) = &g.switch
                && (switch.index < count || switch.objects.iter().any(|&id| !objects.insert(id)))
            {
                return Err(io::Error::other(format!("机关 {i} 组合开关编号或物件重复")));
            }
            for f in g.open.iter().chain(&g.close) {
                if f.combined.is_some() != g.switch.is_some() || f.extra_transforms.len() != g.extra_objects.len()
                    || !f.transform.iter().chain(f.extra_transforms.iter().flatten()).all(|v| v.is_finite()) {
                    return Err(io::Error::other(format!("机关 {i} 帧无效")));
                }
                for c in std::iter::once(&f.original).chain(&f.combined) {
                    if c.flags.len() != g.cells.len() {
                        return Err(io::Error::other(format!("机关 {i} 通行格数不符")));
                    }
                    c.walls.read(&geometry, 36)?;
                    c.support.read(&geometry, 44)?;
                }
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
            g.enabled = g.switch.as_ref().is_some_and(|s| states.get(s.index) == Some(&1));
            g.set(states.get(g.index).copied().unwrap_or(0), true);
        }
    }

    pub fn change(&mut self, index: usize, value: i32) {
        if let Some(g) = self.gates.get_mut(index) {
            g.set(value, false);
        } else {
            for g in &mut self.gates {
                if g.switch.as_ref().is_some_and(|s| s.index == index) {
                    g.enabled = value == 1;
                }
            }
        }
    }

    pub fn pose(&self, object: i64) -> Option<Transform> {
        if self.gates.iter().any(|g| g.enabled && g.switch.as_ref().is_some_and(|s| s.objects.contains(&object))) {
            return Some(Transform::IDENTITY);
        }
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
        if self.gates.iter().all(|g| g.applied == Some((g.opening, g.tick, g.enabled))) {
            return Ok(false);
        }
        // 同一空间桶可能含两扇门，按添加的逆序移除，保留桶里的静态面。
        for g in self.gates.iter().rev() {
            models.remove_layer(&g.layer);
        }
        let mut changed = false;
        for g in &mut self.gates {
            if g.applied != Some((g.opening, g.tick, g.enabled)) {
                let f = g.collision(g.opening, g.tick, g.enabled);
                for (&i, &byte) in g.cells.iter().zip(&f.flags) {
                    changed |= grid.raw[8 + i] != byte;
                    grid.raw[8 + i] = byte;
                }
                let previous = g.applied.map(|(open, i, on)| g.collision(open, i, on));
                if previous.is_none_or(|p| p.walls != f.walls || p.support != f.support) {
                    changed = true;
                    g.layer = Models::read(
                        f.walls.read(&self.geometry, 36)?,
                        f.support.read(&self.geometry, 44)?,
                        [width * 2, height * 2],
                    )?;
                }
                g.applied = Some((g.opening, g.tick, g.enabled));
            }
            models.add_layer(&g.layer)?;
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn scene() -> (Value, Blocking) {
        let raw = vec![1,0,0,0,1,0,1,0,0,0,0,0];
        let grid = Blocking::from_bytes("grid", raw, 1, 1, 1, true).unwrap();
        let frame = |x: i32, normal: &str, combined: &str| json!({
            "flags":normal, "walls":[0,0], "support":[0,0],
            "transform":[1,0,0,x,0,1,0,0,0,0,1,0],
            "combined":{"flags":combined,"walls":[0,0],"support":[0,0]}
        });
        let frames = json!({"fps":10,"remove":[[0,0],[0,0]],"gates":[{
            "index":0,"object":8,"switch":{"index":2,"objects":[9]},
            "cells":[0],"base":"00",
            "open":[frame(0,"00","00"),frame(1,"01","02"),frame(2,"03","00")],
            "close":[frame(1,"01","02"),frame(0,"00","00")]
        }]});
        (frames, grid)
    }

    fn load(scene: &Value, grid: &Blocking) -> io::Result<Gates> {
        Gates::read(&serde_json::to_vec(scene)?, vec![], grid, &mut vec![], &mut vec![], 1)
    }

    #[test]
    fn switch_preserves_clock_and_restores_entry() {
        let (scene, mut grid) = scene();
        let mut gates = load(&scene, &grid).unwrap();
        let mut models = Models::default();
        let mut check = |gates: &mut Gates, expected, x, enabled| {
            gates.apply(&mut grid, &mut models, [1,1]).unwrap();
            assert_eq!(grid.raw[8], expected);
            assert_eq!(gates.pose(8).unwrap().translation.x, x);
            assert_eq!(gates.pose(9).is_some(), enabled);
        };
        gates.change(0, 1);
        gates.advance(0.11);
        check(&mut gates, 1, 1., false);
        gates.change(2, 1);
        check(&mut gates, 2, 1., true);
        gates.advance(0.1);
        check(&mut gates, 0, 2., true);
        gates.enter(&[1]);
        check(&mut gates, 3, 2., false);
        gates.enter(&[1,0,1]);
        check(&mut gates, 0, 2., true);
        gates.change(0, 0);
        gates.change(0, 3);
        gates.change(2, 0);
        gates.advance(1.);
        check(&mut gates, 1, 1., false);
    }

    #[test]
    fn combined_frame_requires_unique_switch_objects_and_complete_data() {
        let (doc, grid) = scene();
        for (key, bad) in [
            ("/switch/index", json!(0)), ("/switch/objects", json!([8])),
            ("/open/1/combined", Value::Null), ("/close/0/combined/flags", json!("")),
            ("/open/2/combined/walls", json!([0,36])), ("/base", json!("ff"))
        ] {
            let mut test = doc.clone();
            *test["gates"][0].pointer_mut(key).unwrap() = bad;
            assert!(load(&test, &grid).is_err(), "{key}");
        }
        let mut old = doc;
        let gate = &mut old["gates"][0];
        gate.as_object_mut().unwrap().remove("switch");
        assert!(load(&old, &grid).is_err());
        let gate = &mut old["gates"][0];
        for key in ["open", "close"] {
            for f in gate[key].as_array_mut().unwrap() {
                f.as_object_mut().unwrap().remove("combined");
            }
        }
        load(&old, &grid).unwrap();
    }
}
