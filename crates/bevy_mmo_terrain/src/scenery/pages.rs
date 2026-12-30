//! MSP1 主包保留实际世界坐标、共用拓扑与动态批。属性块按需到达，实例只引用其片段。
use super::{STRIDE, layout};
#[path = "pages_lod.rs"]
mod lod;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
};
pub use lod::TerrainLod;
pub(crate) use lod::read_levels;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Page {
    pub(crate) digest: [u8; 32],
    pub(crate) len: usize,
}
impl Page {
    pub fn file(&self) -> String {
        const HEX: &[u8] = b"0123456789abcdef";
        let mut name = String::with_capacity(68);
        for &v in &self.digest {
            name.push(HEX[(v >> 4) as usize] as char);
            name.push(HEX[(v & 15) as usize] as char);
        }
        name.push_str(".bin");
        name
    }
    pub fn validate(&self, bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != self.len || Sha256::digest(bytes)[..] != self.digest {
            return Err(format!(
                "地物块 {} 预期 {} 字节，实收 {} 字节或摘要不符",
                self.file(),
                self.len,
                bytes.len()
            ));
        }
        Ok(())
    }
}
pub type Pages = HashMap<Page, Vec<u8>>;
/// 文件名仅含内容摘要和扩展名。宿主异步读取，失败返回明确原因。
#[derive(Resource)]
pub struct PageLoader(pub fn(String) -> bevy::tasks::Task<Result<Vec<u8>, String>>);

/// 本帧可见与预取范围中尚未装配的批数。用于进图完成通知。
#[derive(Default, Resource)]
pub struct Streaming {
    pub pending: usize,
    pub error: Option<String>,
}

pub struct Reader<'a> {
    bytes: &'a [u8],
    lod: Option<&'a [u8]>,
    remaining: usize,
    faces: Vec<Arc<[u8]>>,
    pages: Vec<Page>,
    prototypes: HashMap<usize, usize>,
}

#[derive(Clone)]
pub struct Instance {
    pub(crate) page: Page,
    offset: usize,
    lod: Option<[u32; 2]>,
    head: Box<[u8]>,
    xyz: Arc<[u8]>,
    faces: Arc<[u8]>,
    pub(crate) prototype: Option<(usize, Vec3)>,
}

fn take<'a>(bytes: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    let (result, rest) = bytes
        .split_at_checked(n)
        .ok_or_else(|| format!("地物主包需要 {n} 字节，剩余 {}", bytes.len()))?;
    *bytes = rest;
    Ok(result)
}
fn number(bytes: &mut &[u8]) -> Result<usize, String> {
    Ok(u32::from_le_bytes(take(bytes, 4)?.try_into().unwrap()) as usize)
}
impl<'a> Reader<'a> {
    pub fn new(mut bytes: &'a [u8], batches: usize) -> Result<Self, String> {
        let lod = lod::Directory::read(&mut bytes)?.map(|dir| dir.props);
        if take(&mut bytes, 4)? != b"MSP1" {
            return Err("地物主包标记错误".into());
        }
        let remaining = number(&mut bytes)?;
        let count = number(&mut bytes)?;
        let groups = number(&mut bytes)?;
        if remaining != batches || count > batches || groups > batches {
            return Err(format!(
                "地物主包批次 {remaining}/{batches} 属性块 {count} 拓扑 {groups}"
            ));
        }
        let mut pages = Vec::new();
        for _ in 0..count {
            pages.push(Page {
                digest: take(&mut bytes, 32)?.try_into().unwrap(),
                len: number(&mut bytes)?,
            });
        }
        let mut faces = Vec::new();
        for _ in 0..groups {
            let len = number(&mut bytes)?;
            faces.push(Arc::from(take(&mut bytes, len)?));
        }
        Ok(Self {
            bytes,
            lod,
            remaining,
            faces,
            pages,
            prototypes: default(),
        })
    }
    pub fn finish(self) -> Result<(), String> {
        if self.remaining != 0 || !self.bytes.is_empty() {
            return Err(format!(
                "地物主包剩余 {} 批 {} 字节",
                self.remaining,
                self.bytes.len()
            ));
        }
        Ok(())
    }
    /// 动态物件返回完整网格，静态批只立即生成遮挡所需的位置和三角面。
    pub fn read(
        &mut self,
        vertices: usize,
        indices: usize,
        fixed: bool,
        translated: bool,
    ) -> Result<(Mesh, Option<Instance>), String> {
        let lod = if let Some(rows) = &mut self.lod {
            Some([number(rows)? as u32, number(rows)? as u32])
        } else {
            None
        };
        let bytes = &mut self.bytes;
        self.remaining = self.remaining.checked_sub(1).ok_or("地物批次超出主包")?;
        let n = number(bytes)?;
        if (n != 0) != fixed || n > vertices || !indices.is_multiple_of(3) {
            return Err(format!(
                "地物顶点数 {n}/{vertices}，索引 {indices}，静态 {fixed}"
            ));
        }
        if !fixed {
            return Ok((super::mesh(bytes, vertices, indices)?, None));
        }
        let faces = self
            .faces
            .get(number(bytes)?)
            .ok_or("地物拓扑编号越界")?
            .clone();
        let page = *self.pages.get(number(bytes)?).ok_or("地物属性块编号越界")?;
        let offset = number(bytes)?;
        let group = number(bytes)?;
        let (header, stride, width) = layout(bytes.get(..8).ok_or("缺少地物批头")?)?;
        let head = take(bytes, header)?;
        let size = if stride == STRIDE { 6 } else { 12 };
        if indices.checked_mul(width) != Some(faces.len())
            || n.checked_mul(stride - size)
                .and_then(|len| offset.checked_add(len))
                .is_none_or(|end| end > page.len)
        {
            return Err(format!(
                "地物拓扑长度 {} 或属性偏移 {offset} 越界",
                faces.len()
            ));
        }
        let xyz = take(bytes, n.checked_mul(size).ok_or("地物坐标长度越界")?)?;
        let (positions, ids) = geometry(head, xyz, &faces, size, width)?;
        // 组号只在当前主包内有效，同一帧的新旧场景不能复用不同的网格。
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let prototype = (translated && group != 0).then(|| {
            (
                *self
                    .prototypes
                    .entry(group)
                    .or_insert_with(|| NEXT.fetch_add(1, Ordering::Relaxed)),
                Vec3::from(positions[0]),
            )
        });
        let mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_indices(Indices::U32(ids));
        Ok((
            mesh,
            Some(Instance {
                page,
                offset,
                lod,
                head: head.into(),
                xyz: xyz.into(),
                faces,
                prototype,
            }),
        ))
    }
}

fn geometry(
    head: &[u8],
    xyz: &[u8],
    faces: &[u8],
    size: usize,
    width: usize,
) -> Result<(Vec<[f32; 3]>, Vec<u32>), String> {
    let n = xyz.len() / size;
    let indices = faces.len() / width;
    let f = |p: &[u8]| f32::from_le_bytes(p[..4].try_into().unwrap());
    let origin = [f(&head[8..]), f(&head[12..]), f(&head[16..])];
    let step = f(&head[20..]);
    let positions: Vec<[f32; 3]> = xyz
        .chunks_exact(size)
        .map(|row| {
            std::array::from_fn(|i| {
                if size == 6 {
                    origin[i] + u16::from_le_bytes([row[i * 2], row[i * 2 + 1]]) as f32 * step
                } else {
                    f(&row[i * 4..])
                }
            })
        })
        .collect();
    if !positions.iter().flatten().all(|v| v.is_finite()) {
        return Err("地物位置非有限值".into());
    }
    let mut ids = Vec::with_capacity(indices);
    for face in faces.chunks_exact(3 * width) {
        for i in [0, 2, 1] {
            let row = &face[i * width..];
            let id = if width == 2 {
                u16::from_le_bytes([row[0], row[1]]) as u32
            } else {
                u32::from_le_bytes(row[..4].try_into().unwrap())
            };
            if id as usize >= n {
                return Err(format!("地物索引 {id} 超过顶点数 {n}"));
            }
            ids.push(id);
        }
    }
    Ok((positions, ids))
}

impl Instance {
    pub(crate) fn topology(&self) -> &[u8] {
        &self.faces
    }

    pub(crate) fn baked(&self, compact: bool) -> Option<(usize, usize, Option<(Page, u32)>)> {
        let offset = self.lod?[usize::from(compact)];
        let (_, stride, width) = layout(&self.head).unwrap();
        let n = self.xyz.len() / if stride == STRIDE { 6 } else { 12 };
        Some((
            n,
            self.faces.len() / width,
            (offset != u32::MAX).then_some((self.page, offset)),
        ))
    }

    /// 射线检测只读取已经验证的世界坐标与索引，不依赖外观页或实例局部变换。
    pub(crate) fn world_geometry(&self) -> (Vec<[f32; 3]>, Vec<u32>) {
        let (_, stride, width) = layout(&self.head).unwrap();
        geometry(
            &self.head,
            &self.xyz,
            &self.faces,
            if stride == STRIDE { 6 } else { 12 },
            width,
        )
        .expect("已核对的地物遮挡几何")
    }

    pub fn page(&self) -> Page {
        self.page
    }
    pub fn mesh(&self, pages: &Pages) -> Mesh {
        let (_, stride, width) = layout(&self.head).unwrap();
        let size = if stride == STRIDE { 6 } else { 12 };
        let n = self.xyz.len() / size;
        let attrs = &pages[&self.page][self.offset..];
        let mut bytes = Vec::with_capacity(self.head.len() + n * stride + self.faces.len());
        bytes.extend_from_slice(&self.head);
        for (pos, attr) in self
            .xyz
            .chunks_exact(size)
            .zip(attrs.chunks_exact(stride - size))
        {
            bytes.extend_from_slice(pos);
            bytes.extend_from_slice(attr);
        }
        bytes.extend_from_slice(&self.faces);
        let mut mesh = super::mesh(&mut bytes.as_slice(), n, self.faces.len() / width)
            .expect("已校验的地物实例");
        if let Some((_, origin)) = self.prototype
            && let Some(VertexAttributeValues::Float32x3(p)) =
                mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        {
            for v in p {
                *v = (Vec3::from(*v) - origin).to_array();
            }
        }
        mesh
    }
}
