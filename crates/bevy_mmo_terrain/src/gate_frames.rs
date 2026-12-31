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
    fn support_bytes(self, source: &[u8]) -> io::Result<&[u8]> {
        let data = self.read(source, 1)?;
        if data.starts_with(b"\xff\xff\xff\xffSRF1") {
            if data.len() < 20 { return Err(io::Error::other("机关支撑面头截断")); }
            Ok(data)
        } else {
            self.read(source, 44)
        }
    }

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
struct CollisionFrame<F = Run> {
    flags: F,
    walls: Segment,
    support: Segment,
}

#[derive(Deserialize)]
struct Frame<F = Run> {
    #[serde(flatten)]
    original: CollisionFrame<F>,
    combined: Option<CollisionFrame<F>>,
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
struct Gate<F = Run> {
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
    open: Vec<Frame<F>>,
    close: Vec<Frame<F>>,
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

// 组合区独占一组格子。每条轴按关闭帧、开启帧的顺序映射到去重后的姿态，
// 多轴按行主序查整组通行位。受组合状态影响的几何可与通行位共用状态表。
#[derive(Deserialize)]
struct Overlap {
    tracks: Vec<usize>,
    cells: Vec<usize>,
    #[serde(deserialize_with = "flags")]
    base: Vec<u8>,
    axes: Vec<Vec<usize>>,
    states: Vec<usize>,
    palette: Vec<GridFrame>,
    #[serde(default)]
    geometry: Vec<[Segment; 2]>,
    #[serde(skip)]
    widths: Vec<usize>,
    #[serde(skip)]
    applied: Option<usize>,
    #[serde(skip)]
    layer: Models,
}

#[derive(Deserialize)]
struct GridFrame(#[serde(deserialize_with = "flags")] Vec<u8>);

impl Overlap {
    fn validate(&mut self, gates: &[Gate], grid: &Blocking, cells: &mut HashSet<usize>) -> bool {
        if self.tracks.len() < 2
            || self.tracks.len() != self.axes.len()
            || self.tracks.windows(2).any(|pair| pair[0] >= pair[1])
            || (self.cells.is_empty() && self.geometry.is_empty())
            || (!self.geometry.is_empty() && self.geometry.len() != self.palette.len())
            || !valid_cells(&self.cells, &self.base, grid, cells)
            || self.palette.iter().any(|frame| frame.0.len() != self.cells.len())
            || self.states.iter().any(|&state| state >= self.palette.len())
        {
            return false;
        }
        let mut length = 1_usize;
        for (&track, axis) in self.tracks.iter().zip(&self.axes) {
            let Some(gate) = gates.get(track) else { return false };
            if gate.switch.is_some() || axis.len() != gate.close.len() + gate.open.len() {
                return false;
            }
            let width = axis.iter().copied().max().and_then(|i| i.checked_add(1)).unwrap_or(0);
            if width == 0 || width > axis.len() || axis.iter().copied().collect::<HashSet<_>>().len() != width {
                return false;
            }
            let Some(next) = length.checked_mul(width) else { return false };
            if next > self.states.len() {
                return false;
            }
            self.widths.push(width);
            length = next;
        }
        length == self.states.len()
    }

    fn apply(&mut self, gates: &[Gate], grid: &mut Blocking, geometry: &[u8], size: [usize; 2]) -> io::Result<bool> {
        let mut index = 0;
        for ((&track, axis), &width) in self.tracks.iter().zip(&self.axes).zip(&self.widths) {
            let gate = &gates[track];
            let frame = gate.tick + if gate.opening { gate.close.len() } else { 0 };
            index = index * width + axis[frame];
        }
        let state = self.states[index];
        if self.applied == Some(state) {
            return Ok(false);
        }
        let mut changed = write_flags(&self.cells, &self.palette[state].0, grid);
        if let Some(&[walls, support]) = self.geometry.get(state)
            && self.applied.map(|previous| self.geometry[previous]) != Some([walls, support])
        {
            self.layer = Models::read_layer(walls.read(geometry, 36)?, support.support_bytes(geometry)?, size)?;
            changed = true;
        }
        self.applied = Some(state);
        Ok(changed)
    }
}

fn valid_cells(cells: &[usize], base: &[u8], grid: &Blocking, used: &mut HashSet<usize>) -> bool {
    cells.len() == base.len()
        && cells.iter().zip(base).all(|(&i, b)| used.insert(i) && grid.gate_offset(i).is_some_and(|pos| grid.raw[pos] == *b))
}

fn write_flags(cells: &[usize], flags: &[u8], grid: &mut Blocking) -> bool {
    let mut changed = false;
    for (&i, &byte) in cells.iter().zip(flags) {
        let pos = grid.gate_offset(i).expect("机关格已在装入时校验");
        changed |= grid.raw[pos] != byte;
        grid.raw[pos] = byte;
    }
    changed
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

// 帧文件保持原样。相同通行段只解码一次，帧内按原格序保存字节池偏移。
// 末段允许不足 64 格，使用对应的 cells 长度读取，不补齐也不覆盖邻格。
const BLOCK: usize = 64;
struct Run {
    len: usize,
    offsets: Box<[u32]>,
}

impl Run {
    fn write(&self, cells: &[usize], pool: &[u8], grid: &mut Blocking) -> bool {
        let mut changed = false;
        for (chunk, &offset) in cells.chunks(BLOCK).zip(&self.offsets) {
            let start = offset as usize;
            changed |= write_flags(chunk, &pool[start..start + chunk.len()], grid);
        }
        changed
    }
}

#[derive(Default)]
struct Decoder<'a> {
    index: Option<&'a [u8]>,
    seen: HashMap<&'a str, u32>,
    pool: Vec<u8>,
}

impl<'a> Decoder<'a> {
    fn collision(&mut self, src: CollisionFrame<&'a str>) -> io::Result<CollisionFrame> {
        let text = src.flags;
        if let Some(bytes) = &mut self.index {
            let len = text.parse::<usize>().map_err(io::Error::other)?;
            let n = len.div_ceil(BLOCK);
            let (rows, rest) = bytes.split_at_checked(n * 4).ok_or_else(|| io::Error::other("机关通行段索引截断"))?;
            *bytes = rest;
            let mut offsets = Vec::with_capacity(n);
            for (i, row) in rows.chunks_exact(4).enumerate() {
                let offset = u32::from_le_bytes(row.try_into().unwrap());
                let width = (len - i * BLOCK).min(BLOCK);
                if (offset as usize).checked_add(width).is_none_or(|end| end > self.pool.len()) {
                    return Err(io::Error::other("机关通行段越界"));
                }
                offsets.push(offset);
            }
            return Ok(CollisionFrame { flags: Run { len, offsets: offsets.into_boxed_slice() }, walls: src.walls, support: src.support });
        }
        if !text.is_ascii() || text.len() % 2 != 0 {
            return Err(io::Error::other("机关格编码长度错误"));
        }
        let len = text.len() / 2;
        let mut offsets = Vec::with_capacity(len.div_ceil(BLOCK));
        for i in (0..text.len()).step_by(BLOCK * 2) {
            let part = &text[i..text.len().min(i + BLOCK * 2)];
            let offset = if let Some(&offset) = self.seen.get(part) {
                offset
            } else {
                let offset = u32::try_from(self.pool.len()).map_err(|_| io::Error::other("机关格字典过大"))?;
                for j in (0..part.len()).step_by(2) {
                    self.pool.push(u8::from_str_radix(&part[j..j+2], 16).map_err(io::Error::other)?);
                }
                self.seen.insert(part, offset);
                offset
            };
            offsets.push(offset);
        }
        Ok(CollisionFrame { flags: Run { len, offsets: offsets.into_boxed_slice() }, walls: src.walls, support: src.support })
    }

    fn frames(&mut self, input: Vec<Frame<&'a str>>) -> io::Result<Vec<Frame>> {
        input.into_iter().map(|f| Ok(Frame {
            original: self.collision(f.original)?,
            combined: f.combined.map(|c| self.collision(c)).transpose()?,
            transform: f.transform,
            extra_transforms: f.extra_transforms,
        })).collect()
    }
}

pub struct Gates {
    fps: u32,
    remove: [Segment; 2],
    gates: Vec<Gate>,
    overlaps: Vec<Overlap>,
    pool: Box<[u8]>,
    geometry: Vec<u8>,
}

#[derive(Deserialize)]
struct File<'a> {
    fps: u32,
    remove: [Segment; 2],
    #[serde(borrow)]
    gates: Vec<Gate<&'a str>>,
    #[serde(default)]
    overlaps: Vec<Overlap>,
}

impl<'de> Deserialize<'de> for Gates {
    fn deserialize<D: serde::Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        Self::decode(File::deserialize(reader)?, Decoder::default()).map_err(serde::de::Error::custom)
    }
}

impl Gates {
    // GFR1 是可再生成的运行缓存。元数据保留变换、开关及组合帧，通行段离线去重。
    fn parse(raw: &[u8], geometry: &[u8]) -> io::Result<Self> {
        use sha2::{Sha256, Digest};
        let binary = raw.starts_with(b"GFR2");
        if !binary && !raw.starts_with(b"GFR1") {
            return Ok(serde_json::from_slice(raw)?);
        }
        let invalid = || io::Error::other("机关帧缓存长度或几何摘要不符");
        let (head, body) = raw.split_at_checked(48).ok_or_else(invalid)?;
        let size = |i| u32::from_le_bytes(head[i..i+4].try_into().unwrap()) as usize;
        let (meta, body) = body.split_at_checked(size(4)).ok_or_else(invalid)?;
        let (index, pool) = body.split_at_checked(size(8)).ok_or_else(invalid)?;
        if pool.len() != size(12) || Sha256::digest(geometry)[..] != head[16..] {
            return Err(invalid());
        }
        let doc = if binary {
            bevy_mmo_core::runtime_table::decode(meta)?
        } else {
            serde_json::from_slice(meta)?
        };
        Self::decode(doc, Decoder {
            index: Some(index), pool: pool.to_vec(), seen: HashMap::new(),
        })
    }

    fn decode<'a>(doc: File<'a>, mut decoder: Decoder<'a>) -> io::Result<Self> {
        let mut gates = Vec::with_capacity(doc.gates.len());
        for g in doc.gates {
            gates.push(Gate {
                switch: g.switch, index: g.index, object: g.object, extra_objects: g.extra_objects,
                cells: g.cells, base: g.base,
                open: decoder.frames(g.open)?,
                close: decoder.frames(g.close)?,
                enabled: false, opening: false, elapsed: None, tick: 0, applied: None, layer: Models::default(),
            });
        }
        if decoder.index.is_some_and(|rest| !rest.is_empty()) {
            return Err(io::Error::other("机关缓存含多余通行段"));
        }
        drop(decoder.seen);
        Ok(Self { fps: doc.fps, remove: doc.remove, gates, overlaps: doc.overlaps,
            pool: decoder.pool.into_boxed_slice(), geometry: Vec::new() })
    }
}

pub(super) fn strip<const N: usize>(data: &mut Vec<u8>, removed: &[u8]) -> io::Result<()> {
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
        let mut doc = Self::parse(raw, &geometry)?;
        if doc.gates.len() != count || !(1..=240).contains(&doc.fps) {
            return Err(io::Error::other("场景机关数量或采样率不符"));
        }
        let mut used = HashSet::new();
        let mut objects = HashSet::new();
        for (i, g) in doc.gates.iter_mut().enumerate() {
            if g.index != i
                || std::iter::once(&g.object).chain(&g.extra_objects).any(|&object| !objects.insert(object))
                || (g.cells.is_empty() && g.extra_objects.is_empty() && !doc.overlaps.iter().any(|group| group.tracks.contains(&i)))
                || !valid_cells(&g.cells, &g.base, blocking, &mut used)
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
                    if c.flags.len != g.cells.len() {
                        return Err(io::Error::other(format!("机关 {i} 通行格数不符")));
                    }
                    c.walls.read(&geometry, 36)?;
                    c.support.support_bytes(&geometry)?;
                }
            }
            g.set(0, true);
        }
        for overlap in &mut doc.overlaps {
            if !overlap.validate(&doc.gates, blocking, &mut used) {
                return Err(io::Error::other(format!("组合机关 {:?} 的通行格或状态表无效", overlap.tracks)));
            }
            for &[walls, support] in &overlap.geometry {
                walls.read(&geometry, 36)?;
                support.support_bytes(&geometry)?;
            }
        }
        super::collision::strip_walls(walls, doc.remove[0].read(&geometry, 36)?)?;
        super::support_index::strip(surfaces, doc.remove[1].read(&geometry, 44)?)?;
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
        // 同一空间桶可能含多层机关，按添加的逆序移除，保留桶里的静态面。
        for overlap in self.overlaps.iter().rev().filter(|overlap| !overlap.geometry.is_empty()) {
            models.remove_layer(&overlap.layer);
        }
        for g in self.gates.iter().rev() {
            models.remove_layer(&g.layer);
        }
        let mut changed = false;
        for g in &mut self.gates {
            if g.applied != Some((g.opening, g.tick, g.enabled)) {
                let f = g.collision(g.opening, g.tick, g.enabled);
                changed |= f.flags.write(&g.cells, &self.pool, grid);
                let previous = g.applied.map(|(open, i, on)| g.collision(open, i, on));
                if previous.is_none_or(|p| p.walls != f.walls || p.support != f.support) {
                    changed = true;
                    g.layer = Models::read_layer(
                        f.walls.read(&self.geometry, 36)?,
                        f.support.support_bytes(&self.geometry)?,
                        [width * 2, height * 2],
                    )?;
                }
                g.applied = Some((g.opening, g.tick, g.enabled));
            }
            models.add_layer(&g.layer)?;
        }
        for overlap in &mut self.overlaps {
            changed |= overlap.apply(&self.gates, grid, &self.geometry, [width * 2, height * 2])?;
            if !overlap.geometry.is_empty() {
                models.add_layer(&overlap.layer)?;
            }
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_runs_share_storage_and_keep_partial_tails() {
        let a = "a5".repeat(BLOCK);
        let b = "00".repeat(BLOCK);
        let first = format!("{a}{a}1020");
        let second = format!("{b}{a}1020");
        let mut decoder = Decoder::default();
        let input = |flags| CollisionFrame { flags, walls: Segment(0, 0), support: Segment(0, 0) };
        let x = decoder.collision(input(first.as_str())).unwrap();
        let y = decoder.collision(input(second.as_str())).unwrap();
        assert_eq!(decoder.pool.len(), BLOCK * 2 + 2);
        assert_eq!(&*x.flags.offsets, &[0, 0, 64]);
        assert_eq!(&*y.flags.offsets, &[66, 0, 64]);
        assert_eq!(x.flags.len, 130);
        for bad in ["abc", "ZZ", "é"] {
            assert!(decoder.collision(input(bad)).is_err());
        }
    }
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
    fn indexed_frames_validate_boundaries_and_geometry_pairing() {
        use sha2::{Digest, Sha256};
        let (mut doc, grid) = scene();
        let mut runs = Vec::new();
        for name in ["open", "close"] {
            for frame in doc["gates"][0][name].as_array_mut().unwrap() {
                for kind in ["flags", "combined"] {
                    let flag = if kind == "flags" { &mut frame[kind] } else { &mut frame[kind]["flags"] };
                    runs.extend(u32::from_str_radix(flag.as_str().unwrap(), 16).unwrap().to_le_bytes());
                    *flag = json!("1");
                }
            }
        }
        let meta = serde_json::to_vec(&doc).unwrap();
        let mut raw = b"GFR1".to_vec();
        for n in [meta.len(), runs.len(), 4] { raw.extend((n as u32).to_le_bytes()); }
        raw.extend(Sha256::digest([]));
        raw.extend(meta);
        let start = raw.len();
        raw.extend(runs);
        raw.extend([0,1,2,3]);
        let cached = Gates::read(&raw, vec![], &grid, &mut vec![], &mut vec![], 1).unwrap();
        assert_eq!(cached.gates[0].open[1].combined.as_ref().unwrap().flags.offsets[0], 2);
        assert!(Gates::parse(&raw, &[1]).is_err());
        assert!(Gates::parse(&raw[..raw.len()-1], &[]).is_err());
        raw[start] = 4;
        assert!(Gates::parse(&raw, &[]).is_err());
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

    fn overlap_scene() -> Value {
        let frame = |x: i32| json!({
            "flags":"", "walls":[0,0], "support":[0,0],
            "transform":[1,0,0,x,0,1,0,0,0,0,1,0]
        });
        let gate = |index: usize| json!({
            "index":index, "object":8 + index, "cells":[], "base":"",
            "open":[frame(0),frame(1)], "close":[frame(1),frame(0)]
        });
        json!({
            "fps":10, "remove":[[0,0],[0,0]], "gates":[gate(0),gate(1)],
            "overlaps":[{
                "tracks":[0,1], "cells":[0], "base":"00", "axes":[[1,0,0,1],[1,0,0,1]],
                "states":[0,1,2,3], "palette":["00","01","02","07"]
            }]
        })
    }

    #[test]
    fn overlapping_animations_follow_their_own_clocks() {
        let (_, mut grid) = scene();
        let doc = overlap_scene();
        let mut gates = Gates::read(&serde_json::to_vec(&doc).unwrap(), vec![], &grid, &mut vec![], &mut vec![], 2).unwrap();
        let mut models = Models::default();
        let mut check = |gates: &mut Gates, expected, left, right| {
            gates.apply(&mut grid, &mut models, [1,1]).unwrap();
            assert_eq!(grid.raw[8], expected);
            assert_eq!(gates.pose(8).unwrap().translation.x, left);
            assert_eq!(gates.pose(9).unwrap().translation.x, right);
            assert!(!gates.apply(&mut grid, &mut models, [1,1]).unwrap());
        };
        check(&mut gates, 0, 0., 0.);
        gates.change(0, 1);
        gates.advance(0.05);
        gates.change(1, 1);
        gates.advance(0.06);
        check(&mut gates, 2, 1., 0.);
        gates.change(0, 3);
        gates.advance(0.05);
        check(&mut gates, 7, 1., 1.);
        gates.change(0, 0);
        gates.advance(0.11);
        check(&mut gates, 1, 0., 1.);
        gates.enter(&[1, 1]);
        check(&mut gates, 7, 1., 1.);
        gates.enter(&[]);
        check(&mut gates, 0, 0., 0.);
    }

    #[test]
    fn overlapping_animations_replace_their_shared_support_layer() {
        let (_, mut grid) = scene();
        let mut doc = overlap_scene();
        let group = &mut doc["overlaps"][0];
        group["cells"] = json!([]);
        group["base"] = json!("");
        group["palette"] = json!(["", "", "", ""]);
        group["geometry"] = json!([
            [[0, 0], [0, 0]], [[0, 0], [0, 44]],
            [[0, 0], [0, 0]], [[0, 0], [44, 44]]
        ]);
        let mut geometry = Vec::new();
        for y in [1.0_f32, 2.0] {
            geometry.extend(0_u32.to_le_bytes());
            for v in [y, 0., y, 0., 0.5, y, 0., 0., y, -0.5] {
                geometry.extend(v.to_le_bytes());
            }
        }
        let data = serde_json::to_vec(&doc).unwrap();
        let mut gates = Gates::read(&data, geometry, &grid, &mut vec![], &mut vec![], 2).unwrap();
        let mut models = Models::default();
        let point = Vec2::splat(0.1);
        for (states, height) in [([0, 0], 0.), ([0, 1], 1.), ([1, 1], 2.), ([1, 0], 0.), ([0, 1], 1.)] {
            gates.enter(&states);
            gates.apply(&mut grid, &mut models, [1, 1]).unwrap();
            assert_eq!(models.support(point, 0., Vec3::Y).0, height);
            assert!(!gates.apply(&mut grid, &mut models, [1, 1]).unwrap());
        }
    }

    #[test]
    fn overlap_rejects_bad_cells_indices_and_incomplete_pose_products() {
        let (_, grid) = scene();
        let doc = overlap_scene();
        for (key, bad) in [
            ("tracks", json!([1,0])), ("tracks", json!([0,2])), ("cells", json!([7])),
            ("base", json!("ff")), ("axes", json!([[1,0],[1,0,0,1]])),
            ("axes", json!([[2,0,0,2],[1,0,0,1]])), ("states", json!([0,1,2])),
            ("states", json!([0,1,2,4])), ("palette", json!(["00","01","02","0700"])),
            ("geometry", json!([[[0,0],[0,0]]])),
            ("geometry", json!([[[0,0],[0,0]],[[0,0],[0,0]],[[0,0],[0,0]],[[1,0],[0,0]]])),
        ] {
            let mut test = doc.clone();
            test["overlaps"][0][key] = bad;
            assert!(Gates::read(&serde_json::to_vec(&test).unwrap(), vec![], &grid, &mut vec![], &mut vec![], 2).is_err(), "{key}");
        }
        let mut test = doc;
        let duplicate = test["overlaps"][0].clone();
        test["overlaps"].as_array_mut().unwrap().push(duplicate);
        assert!(Gates::read(&serde_json::to_vec(&test).unwrap(), vec![], &grid, &mut vec![], &mut vec![], 2).is_err());
    }
}
